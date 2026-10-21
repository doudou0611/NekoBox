//! Resolve all source IDs before any parallel detail fetch begins.
use super::*;
use crate::domain::{models::MetadataCandidate, requests::SearchMetadataRequest};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Debug)]
pub(crate) struct Plan {
    pub bindings: BTreeMap<String, String>,
    pub aliases: Vec<String>,
    pub warnings: Vec<String>,
    pub budgets: BTreeMap<String, std::time::Duration>,
    blocked: BTreeSet<String>,
}

fn normalized(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if ('\u{ff01}'..='\u{ff5e}').contains(&c) {
                char::from_u32(c as u32 - 0xfee0).unwrap_or(c)
            } else {
                c
            }
        })
        .filter(|c| c.is_alphanumeric() || *c == '+')
        .flat_map(char::to_lowercase)
        .collect()
}

fn valid(provider: &str, value: &str) -> bool {
    let value = if provider == "vndb" {
        let Some(value) = value.strip_prefix('v') else {
            return false;
        };
        value
    } else {
        value
    };
    !value.is_empty()
        && value.len() <= 20
        && value.bytes().all(|c| c.is_ascii_digit())
        && value.bytes().any(|c| c != b'0')
}

impl Plan {
    fn add(&mut self, source: &str, ids: BTreeSet<String>, origin: &str) {
        if self.blocked.contains(source) {
            return;
        }
        if ids.len() != 1 {
            if !ids.is_empty() && !self.bindings.contains_key(source) {
                self.blocked.insert(source.into());
                self.warnings
                    .push(format!("{source}：{origin} 返回多个作品 ID，未自动绑定。"));
            }
            return;
        }
        let id = ids.into_iter().next().unwrap();
        if let Some(existing) = self.bindings.get(source) {
            if existing != &id {
                self.warnings.push(format!(
                    "{source}：{origin} 与已确认 ID 冲突，保留已确认 ID。"
                ));
            }
        } else {
            self.bindings.insert(source.into(), id);
        }
    }

    fn catalog(&mut self, work: &serde_json::Value) {
        for source in ["vndb", "bangumi", "steam", "ymgal", "hikarinagi"] {
            let ids = work["refs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| {
                    (r["source"].as_str() == Some(source))
                        .then(|| r["external_id"].as_str())
                        .flatten()
                })
                .filter(|id| valid(source, id))
                .collect::<BTreeSet<_>>();
            if self
                .bindings
                .get(source)
                .is_some_and(|id| !ids.is_empty() && !ids.contains(id.as_str()))
            {
                self.warnings
                    .push("Catalog 与已确认作品 ID 冲突，未采用该条关联或别名。".into());
                return;
            }
        }
        if let Some(id) = work["id"].as_str().filter(|id| valid("kun", id)) {
            self.add("kun", BTreeSet::from([id.into()]), "Catalog");
        }
        for source in ["vndb", "bangumi", "steam", "ymgal", "hikarinagi"] {
            let ids = work["refs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| {
                    let id = r["external_id"].as_str()?;
                    (r["source"].as_str() == Some(source) && valid(source, id))
                        .then(|| id.to_owned())
                })
                .collect();
            self.add(source, ids, "Catalog");
        }
        self.aliases.extend(kun::identity_names(work));
    }

    fn local_map(&mut self) {
        // Mapping data contains only links whose upstream similarity is exactly 1.0.
        // A reverse ID that points at several VNDB works must never pick the first row.
        static ROWS: std::sync::OnceLock<Vec<[u64; 4]>> = std::sync::OnceLock::new();
        let rows = ROWS.get_or_init(|| {
            include_str!("../../data/potato-exact-mappings.tsv")
                .lines()
                .filter_map(|line| {
                    let values = line
                        .split('\t')
                        .map(str::parse::<u64>)
                        .collect::<std::result::Result<Vec<_>, _>>()
                        .ok()?;
                    values.try_into().ok()
                })
                .collect()
        });
        let sources = ["vndb", "bangumi", "ymgal", "steam"];
        let Some((column, anchor)) = sources.iter().enumerate().find_map(|(column, source)| {
            let id = self.bindings.get(*source)?;
            let id = if *source == "vndb" {
                id.strip_prefix('v')?
            } else {
                id
            };
            Some((column, id.parse::<u64>().ok()?))
        }) else {
            return;
        };
        let mut matches = rows
            .iter()
            .filter(|row| anchor > 0 && row[column] == anchor);
        let Some(row) = matches.next() else {
            return;
        };
        if matches.next().is_some() {
            return;
        }
        let links = sources
            .into_iter()
            .zip(row)
            .filter(|(_, id)| **id > 0)
            .map(|(source, id)| {
                (
                    source,
                    if source == "vndb" {
                        format!("v{id}")
                    } else {
                        id.to_string()
                    },
                )
            })
            .collect::<Vec<_>>();
        if links
            .iter()
            .any(|(source, id)| self.bindings.get(*source).is_some_and(|old| old != id))
        {
            self.warnings
                .push("本地映射与已确认作品关联冲突，未采用该映射。".into());
            return;
        }
        for (source, id) in links {
            self.add(source, BTreeSet::from([id]), "本地映射");
        }
    }
}

pub(crate) fn resolve(
    b: &Backend,
    bindings: BTreeMap<String, String>,
    aliases: Vec<String>,
    providers: &[String],
) -> Result<Plan> {
    resolve_with(
        b,
        bindings,
        aliases,
        providers,
        kun::identity,
        metadata_sources::search_one,
    )
}

pub(crate) fn resolve_refresh(
    b: &Backend,
    bindings: BTreeMap<String, String>,
    aliases: Vec<String>,
    providers: &[String],
) -> Result<Plan> {
    if metadata_sources::get(b)?.scraper == "mixed" {
        resolve(b, bindings, aliases, providers)
    } else {
        resolve_with(
            b,
            bindings,
            aliases,
            providers,
            |_, _, _| Ok(None),
            metadata_sources::search_one,
        )
    }
}

fn resolve_with(
    b: &Backend,
    bindings: BTreeMap<String, String>,
    aliases: Vec<String>,
    providers: &[String],
    catalog: impl FnOnce(
        &Backend,
        &BTreeMap<String, String>,
        &[String],
    ) -> Result<Option<serde_json::Value>>,
    search: impl Fn(&Backend, &SearchMetadataRequest) -> Result<Vec<MetadataCandidate>> + Sync,
) -> Result<Plan> {
    b.ensure_search_active()?;
    let mut plan = Plan {
        bindings,
        aliases,
        ..Plan::default()
    };
    // A month-moon-only anchor needs the offline map to reach Catalog by VNDB ID.
    // Otherwise Catalog gets first choice and the offline map only fills gaps.
    let mut query_bindings = plan.bindings.clone();
    if !["kun", "vndb", "bangumi", "steam"]
        .iter()
        .any(|p| query_bindings.contains_key(*p))
    {
        let mut bridge = Plan {
            bindings: query_bindings,
            ..Plan::default()
        };
        bridge.local_map();
        query_bindings = bridge.bindings;
    }
    let scope = metadata_sources::source_scope(b, "kun")?;
    match catalog(&scope, &query_bindings, &plan.aliases) {
        Ok(Some(work)) => plan.catalog(&work),
        Ok(None) => {}
        Err(e) if e.0 == ErrorCode::Cancelled => return Err(e),
        Err(e) => plan.warnings.push(format!(
            "Catalog 作品关联未完成：{}；继续使用已有 ID 与来源搜索。",
            e.1
        )),
    }
    if providers.iter().any(|p| p == "kun") {
        if let Some(deadline) = scope.metadata_deadline {
            plan.budgets.insert(
                "kun".into(),
                deadline.saturating_duration_since(std::time::Instant::now()),
            );
        }
    }
    plan.local_map();
    plan.aliases
        .retain(|a| !a.trim().is_empty() && a.chars().count() <= 200);
    plan.aliases.sort();
    plan.aliases.dedup();
    let missing = providers
        .iter()
        .filter(|p| !plan.bindings.contains_key(*p) && !plan.blocked.contains(*p))
        .collect::<Vec<_>>();
    let resolved = std::thread::scope(|scope| {
        let jobs = missing
            .into_iter()
            .map(|provider| {
                let search = &search;
                let aliases = &plan.aliases;
                let budgets = &plan.budgets;
                scope.spawn(move || {
                    let mut worker = metadata_sources::source_scope(b, provider)?;
                    if let Some(remaining) = budgets.get(provider) {
                        let deadline = std::time::Instant::now() + *remaining;
                        worker.metadata_deadline = Some(
                            worker
                                .metadata_deadline
                                .map_or(deadline, |d| d.min(deadline)),
                        );
                    }
                    let mut seen = BTreeSet::new();
                    for alias in aliases {
                        worker.ensure_search_active()?;
                        for candidate in search(
                            &worker,
                            &SearchMetadataRequest {
                                manual: false,
                                batch_id: None,
                                query: alias.clone(),
                                providers: vec![provider.clone()],
                                cache: true,
                            },
                        )? {
                            if candidate.provider == *provider
                                && candidate.confidence >= 0.9
                                && valid(provider, &candidate.remote_id)
                                && aliases.iter().any(|a| {
                                    normalized(a) == normalized(&candidate.title)
                                        || candidate
                                            .subtitle
                                            .as_ref()
                                            .is_some_and(|s| normalized(a) == normalized(s))
                                })
                            {
                                seen.insert(candidate.remote_id);
                            }
                        }
                        if !seen.is_empty() {
                            break;
                        }
                    }
                    Ok((
                        provider.clone(),
                        seen,
                        worker
                            .metadata_deadline
                            .map(|d| d.saturating_duration_since(std::time::Instant::now())),
                    ))
                })
            })
            .collect::<Vec<_>>();
        jobs.into_iter()
            .map(|j| {
                j.join()
                    .unwrap_or_else(|_| Err(invalid("来源作品匹配任务异常。")))
            })
            .collect::<Vec<Result<_>>>()
    });
    for result in resolved {
        match result {
            Ok((source, ids, deadline)) => {
                if let Some(deadline) = deadline {
                    plan.budgets.insert(source.clone(), deadline);
                }
                if ids.is_empty() {
                    plan.warnings
                        .push(format!("{source}：未找到唯一的同作品匹配，未补充资料。"));
                } else {
                    plan.add(&source, ids, "名称搜索");
                }
            }
            Err(e) if e.0 == ErrorCode::Cancelled => return Err(e),
            Err(e) => plan.warnings.push(format!("来源作品匹配未完成：{}", e.1)),
        }
    }
    b.ensure_search_active()?;
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Fixture {
        root: PathBuf,
        b: Backend,
    }
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("neko-identity-{}", id()));
            let b = Backend::open(root.clone()).unwrap();
            Self { root, b }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
    fn anchors(provider: &str, id: &str) -> BTreeMap<String, String> {
        BTreeMap::from([(provider.into(), id.into())])
    }
    fn candidate(provider: &str, remote: &str) -> MetadataCandidate {
        MetadataCandidate {
            title_ja: None,
            title_zh: None,
            title_en: None,
            provider: provider.into(),
            remote_id: remote.into(),
            title: "Shared Title".into(),
            subtitle: None,
            cover_url: None,
            has_chinese_description: None,
            confidence: 1.0,
            matched_fields: vec![],
            explanation: String::new(),
            fetched_at: now(),
            cached: false,
        }
    }
    #[test]
    fn offline_map_resolves_month_moon_without_network_or_title_guessing() {
        let f = Fixture::new();
        let plan = resolve_with(
            &f.b,
            anchors("vndb", "v10680"),
            vec![],
            &["bangumi".into(), "ymgal".into()],
            |_, ids, _| {
                assert_eq!(ids["vndb"], "v10680");
                Ok(None)
            },
            |_, _| panic!("mapped sources must not be searched"),
        )
        .unwrap();
        assert_eq!(plan.bindings["bangumi"], "44123");
        assert_eq!(plan.bindings["ymgal"], "31147");
        assert_eq!(plan.bindings["steam"], "1776970");
        assert!(!plan.bindings.contains_key("kun"));
    }
    #[test]
    fn catalog_refs_ignore_release_ids_and_preserve_selected_identity() {
        let f = Fixture::new();
        let plan = resolve_with(
            &f.b,
            anchors("kun", "39"),
            vec![],
            &["vndb".into(), "bangumi".into(), "ymgal".into()],
            |_, _, _| {
                Ok(Some(json!({
                    "id":"39", "display_name":"Shared Title", "refs":[
                        {"source":"vndb","external_id":"r21673"},
                        {"source":"vndb","external_id":"v10680"},
                        {"source":"bangumi","external_id":"44123"}
                    ]
                })))
            },
            |_, _| panic!("all IDs should be resolved"),
        )
        .unwrap();
        assert_eq!(plan.bindings["kun"], "39");
        assert_eq!(plan.bindings["vndb"], "v10680");
        assert_eq!(plan.bindings["ymgal"], "31147");
    }
    #[test]
    fn catalog_failure_keeps_anchor_and_conflicting_offline_map_cannot_replace_it() {
        let f = Fixture::new();
        let mut ids = anchors("vndb", "v10680");
        ids.insert("bangumi".into(), "9999999".into());
        let plan = resolve_with(
            &f.b,
            ids,
            vec![],
            &[],
            |_, _, _| Err(ServiceError(ErrorCode::NetworkUnavailable, "offline")),
            |_, _| panic!("no source enabled"),
        )
        .unwrap();
        assert_eq!(plan.bindings["bangumi"], "9999999");
        assert!(!plan.bindings.contains_key("ymgal"));
        assert!(plan.warnings.len() >= 2);
    }
    #[test]
    fn conflicting_catalog_cannot_leak_its_other_ids_or_aliases() {
        let mut plan = Plan {
            bindings: anchors("vndb", "v10680"),
            ..Plan::default()
        };
        plan.catalog(&json!({"id":"99","display_name":"Wrong Work","refs":[
            {"source":"vndb","external_id":"v9999999"},
            {"source":"bangumi","external_id":"99"}
        ]}));
        assert_eq!(plan.bindings.len(), 1);
        assert!(plan.aliases.is_empty());
        assert_eq!(plan.warnings.len(), 1);
    }
    #[test]
    fn ambiguous_search_is_skipped_and_sequel_plus_is_not_discarded() {
        let f = Fixture::new();
        let plan = resolve_with(
            &f.b,
            BTreeMap::new(),
            vec!["Shared Title".into()],
            &["hikarinagi".into(), "ymgal".into()],
            |_, _, _| Ok(None),
            |_, q| {
                if q.providers[0] == "hikarinagi" {
                    Ok(vec![
                        candidate("hikarinagi", "1"),
                        candidate("hikarinagi", "2"),
                    ])
                } else {
                    let mut c = candidate("ymgal", "3");
                    c.title.push('+');
                    Ok(vec![c])
                }
            },
        )
        .unwrap();
        assert!(plan.bindings.is_empty());
        assert_eq!(plan.warnings.len(), 2);
    }
    #[test]
    fn all_searches_finish_before_parallel_details_start() {
        let f = Fixture::new();
        let finished = AtomicUsize::new(0);
        let providers = vec!["hikarinagi".into(), "ymgal".into()];
        let plan = resolve_with(
            &f.b,
            BTreeMap::new(),
            vec!["Shared Title".into()],
            &providers,
            |_, _, _| Ok(None),
            |_, q| {
                std::thread::sleep(std::time::Duration::from_millis(
                    if q.providers[0] == "ymgal" { 40 } else { 5 },
                ));
                finished.fetch_add(1, Ordering::SeqCst);
                Ok(vec![candidate(&q.providers[0], "7")])
            },
        )
        .unwrap();
        let outcomes = metadata_parallel::gather(&f.b, &providers, |_, provider| {
            assert_eq!(finished.load(Ordering::SeqCst), 2);
            (plan.bindings.get(provider).cloned(), Err(missing()))
        })
        .unwrap();
        assert_eq!(outcomes.len(), 2);
        assert_eq!(plan.budgets.len(), 2);
    }
    #[test]
    fn catalog_time_is_deducted_but_other_source_barriers_do_not_spend_its_budget() {
        let f = Fixture::new();
        let mut b = f.b.clone();
        let mut config = metadata_sources::Config::default();
        config.source_timeouts.insert("kun".into(), 1);
        b.metadata_snapshot = Some(config);
        let plan = resolve_with(
            &b,
            anchors("kun", "39"),
            vec!["Shared Title".into()],
            &["kun".into(), "hikarinagi".into()],
            |_, _, _| {
                std::thread::sleep(std::time::Duration::from_millis(40));
                Ok(None)
            },
            |_, q| {
                std::thread::sleep(std::time::Duration::from_millis(80));
                Ok(vec![candidate(&q.providers[0], "7")])
            },
        )
        .unwrap();
        assert!(plan.budgets["kun"] <= std::time::Duration::from_millis(970));
        assert!(plan.budgets["kun"] > std::time::Duration::from_millis(800));
    }
    #[test]
    fn cancellation_never_returns_resolved_ids_for_detail_fetch() {
        let f = Fixture::new();
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut b = f.b.clone();
        b.metadata_search_cancelled = Some(flag.clone());
        let result = resolve_with(
            &b,
            BTreeMap::new(),
            vec!["Shared Title".into()],
            &["hikarinagi".into()],
            |_, _, _| Ok(None),
            |_, q| {
                flag.store(true, Ordering::Release);
                Ok(vec![candidate(&q.providers[0], "1")])
            },
        );
        assert_eq!(result.unwrap_err().0, ErrorCode::Cancelled);
    }
}
