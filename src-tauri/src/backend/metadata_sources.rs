//! Ordered, task-scoped source selection; no disabled provider is called implicitly.
use super::*;
use crate::domain::{
    models::{MatchResult, MetadataCandidate},
    requests::{ConfirmMetadataMatchRequest, SearchMetadataRequest},
};
use serde::{Deserialize, Serialize};
pub const SETTING: &str = "metadata.sources";
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Source {
    pub provider: String,
    pub enabled: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    pub sources: Vec<Source>,
    #[serde(default = "default_scraper")]
    pub scraper: String,
    #[serde(default)]
    pub source_timeouts: std::collections::BTreeMap<String, u64>,
    #[serde(default)]
    pub field_orders: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub background_art: super::showroom_art::Policy,
}
fn default_scraper() -> String {
    "mixed".into()
}
pub const PROVIDERS: [&str; 5] = ["hikarinagi", "bangumi", "vndb", "ymgal", "kun"];
pub const FIELDS: [&str; 14] = [
    "title_ja",
    "title_zh",
    "title_en",
    "description",
    "cover",
    "developer",
    "publisher",
    "release_date",
    "tags",
    "rating",
    "expected_play_time",
    "engine",
    "characters",
    "staff",
];
pub fn field_group(field: &str) -> &str {
    match field.strip_suffix("_translation").unwrap_or(field) {
        "description_zh" => "description",
        "cover_path" | "cover_url" => "cover",
        "source_tags" => "tags",
        "source_rating" => "rating",
        // Legacy alternate titles had no language identity; keep them on the Japanese title lane.
        "title" | "title_alt" => "title_ja",
        "title_zh_translation" => "title_zh",
        other => other,
    }
}
impl Default for Config {
    fn default() -> Self {
        Self {
            sources: ["kun", "hikarinagi", "ymgal", "vndb", "bangumi"]
                .into_iter()
                .map(|s| Source {
                    provider: s.into(),
                    enabled: s == "hikarinagi",
                })
                .collect(),
            scraper: default_scraper(),
            source_timeouts: Default::default(),
            field_orders: Default::default(),
            background_art: Default::default(),
        }
    }
}
impl Config {
    pub fn validate(&self) -> Result<()> {
        self.background_art.validate()?;
        let mut names = self
            .sources
            .iter()
            .map(|s| s.provider.as_str())
            .collect::<Vec<_>>();
        names.sort_unstable();
        let mut expected = PROVIDERS.to_vec();
        // Direct database projections also validate old three/four-source snapshots.
        expected.retain(|p| !matches!(*p, "ymgal" | "kun") || names.contains(p));
        expected.sort_unstable();
        if names != expected
            || !self.sources.iter().any(|s| s.enabled)
            || (self.scraper != "mixed"
                && !self
                    .sources
                    .iter()
                    .any(|s| s.provider == self.scraper && s.enabled))
        {
            return Err(invalid(
                "请保留全部来源，且至少启用一个来源；单源刮削器需要启用对应来源。",
            ));
        }
        if self
            .source_timeouts
            .iter()
            .any(|(p, t)| !PROVIDERS.contains(&p.as_str()) || !(1..=120).contains(t))
        {
            return Err(invalid("每个来源的最长等待时间应为 1～120 秒。"));
        }
        for (field, order) in &self.field_orders {
            if !FIELDS.contains(&field.as_str())
                || order.len() > PROVIDERS.len()
                || order.iter().any(|p| !PROVIDERS.contains(&p.as_str()))
                || order.iter().collect::<std::collections::HashSet<_>>().len() != order.len()
            {
                return Err(invalid("字段来源顺序无效，请选择不重复的资料来源。"));
            }
        }
        Ok(())
    }
    pub fn normalize(&mut self) {
        self.background_art.normalize();
        for provider in ["ymgal", "kun"] {
            if !self.sources.iter().any(|s| s.provider == provider) {
                self.sources.push(Source {
                    provider: provider.into(),
                    enabled: false,
                });
            }
        }
        // Upgrade the legacy mixed display-name list to the Japanese title.
        if let Some(legacy) = self.field_orders.remove("title") {
            self.field_orders.entry("title_ja".into()).or_insert(legacy);
        }
        self.field_orders.remove("title_alt");
    }
    pub fn enabled(&self) -> Vec<String> {
        self.sources
            .iter()
            .filter(|s| {
                s.enabled
                    && (self.scraper == "mixed" || s.provider == self.scraper)
                    && (self.scraper != "mixed"
                        || self.field_orders.len() != FIELDS.len()
                        || self
                            .field_orders
                            .values()
                            .any(|order| order.contains(&s.provider)))
            })
            .map(|s| s.provider.clone())
            .collect()
    }
    pub fn order(&self, field: &str) -> Vec<String> {
        let enabled = self.enabled();
        if self.scraper != "mixed" {
            return enabled;
        }
        self.field_orders
            .get(field_group(field))
            .unwrap_or(&enabled)
            .iter()
            .filter(|p| enabled.contains(p))
            .cloned()
            .collect()
    }
    pub fn orders(&self) -> std::collections::BTreeMap<String, Vec<String>> {
        FIELDS
            .into_iter()
            .map(|f| (f.into(), self.order(f)))
            .collect()
    }
}

pub fn get(b: &Backend) -> Result<Config> {
    let mut config = if let Some(snapshot) = &b.metadata_snapshot {
        snapshot.clone()
    } else {
        b.database()?.setting(SETTING)?.unwrap_or_default()
    };
    config.normalize();
    config.validate()?;
    Ok(config)
}
pub fn save(b: &Backend, mut c: Config) -> Result<Config> {
    c.normalize();
    c.validate()?;
    b.database()?.put_setting(SETTING, &c)?;
    Ok(c)
}
pub(crate) fn search_one(b: &Backend, q: &SearchMetadataRequest) -> Result<Vec<MetadataCandidate>> {
    let b = source_scope(b, &q.providers[0])?;
    match q.providers[0].as_str() {
        "bangumi" => bangumi::search_metadata(&b, q),
        "vndb" => vndb::search(&b, q),
        "hikarinagi" => hikarinagi::search(&b, q),
        "ymgal" => ymgal::search(&b, q),
        "kun" => kun::search(&b, q),
        _ => Err(invalid("未知资料来源。")),
    }
}
pub(crate) fn source_scope(b: &Backend, provider: &str) -> Result<Backend> {
    let mut scope = b.clone();
    let config = get(b)?;
    let seconds = config
        .source_timeouts
        .get(provider)
        .copied()
        .or_else(|| {
            (provider == "steam")
                .then(|| config.source_timeouts.values().copied().max())
                .flatten()
        })
        // Banners are multi-megabyte PNGs, unlike catalog JSON.
        .unwrap_or(if provider == "potatovn" { 45 } else { 15 });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    scope.metadata_deadline = Some(
        b.metadata_deadline
            .map_or(deadline, |current| current.min(deadline)),
    );
    Ok(scope)
}
pub(crate) fn remaining(b: &Backend) -> std::time::Duration {
    b.metadata_deadline
        .map(|d| {
            d.saturating_duration_since(std::time::Instant::now())
                .max(std::time::Duration::from_millis(1))
        })
        .unwrap_or(std::time::Duration::from_secs(15))
}

pub fn search(b: &Backend, q: &SearchMetadataRequest) -> Result<Vec<MetadataCandidate>> {
    let report = search_report(b, q)?;
    if report.candidates.is_empty() {
        if let Some(error) = report.failure {
            return Err(error);
        }
    }
    Ok(report.candidates)
}
#[derive(Serialize)]
pub struct SearchReport {
    pub candidates: Vec<MetadataCandidate>,
    pub warnings: Vec<String>,
    #[serde(skip)]
    failure: Option<ServiceError>,
}
/// Import pickers use Catalog for presentation/identity without enabling its fields.
pub(crate) fn search_import_report(b: &Backend, q: &SearchMetadataRequest) -> Result<SearchReport> {
    search_import_with(b, q, kun::search, search_report)
}
fn search_import_with(
    b: &Backend,
    q: &SearchMetadataRequest,
    catalog: impl FnOnce(&Backend, &SearchMetadataRequest) -> Result<Vec<MetadataCandidate>>,
    fallback: impl FnOnce(&Backend, &SearchMetadataRequest) -> Result<SearchReport>,
) -> Result<SearchReport> {
    b.ensure_search_active()?;
    let mut snapshot = b.clone();
    if let Some(batch) = &q.batch_id {
        snapshot.metadata_snapshot = Some(import_metadata::batch_config(b, batch)?);
        snapshot.import_batch = Some(batch.clone());
    }
    if !q.providers.is_empty() || (!q.manual && get(&snapshot)?.scraper != "mixed") {
        return fallback(&snapshot, q);
    }
    let scope = source_scope(&snapshot, "kun")?;
    let found = catalog(
        &scope,
        &SearchMetadataRequest {
            manual: false,
            batch_id: None,
            query: q.query.clone(),
            providers: vec!["kun".into()],
            cache: q.cache,
        },
    );
    b.ensure_search_active()?;
    if let Some(batch) = &q.batch_id {
        import_metadata::batch_config(b, batch)?;
    }
    let warning = match found {
        Ok(candidates) if !candidates.is_empty() => {
            return Ok(SearchReport {
                candidates,
                warnings: vec![],
                failure: None,
            })
        }
        Ok(_) => None,
        Err(e) if e.0 == ErrorCode::Cancelled => return Err(e),
        Err(e) => Some(source_warning("kun", &e)),
    };
    let mut report = fallback(&snapshot, q)?;
    if let Some(warning) = warning {
        report.warnings.insert(0, warning);
    }
    Ok(report)
}
fn source_warning(provider: &str, error: &ServiceError) -> String {
    let label = match provider {
        "hikarinagi" => "Hikarinagi",
        "ymgal" => "月幕 Galgame",
        "kun" => "鲲 Galgame",
        "bangumi" => "Bangumi",
        "vndb" => "VNDB",
        _ => provider,
    };
    if error.1.contains("超时") || error.1.to_lowercase().contains("timed out") {
        format!("{label}：来源等待超时，已跳过该源。")
    } else {
        format!("{label}：{}", error.1)
    }
}
pub(crate) fn search_report(b: &Backend, q: &SearchMetadataRequest) -> Result<SearchReport> {
    b.ensure_search_active()?;
    let mut snapshot = b.clone();
    snapshot.metadata_snapshot = Some(get(b)?);
    if let Some(id) = &q.batch_id {
        snapshot.metadata_snapshot = Some(import_metadata::batch_config(b, id)?);
        snapshot.import_batch = Some(id.clone());
    }
    if q.manual {
        let mut config = get(&snapshot)?;
        config.scraper = "mixed".into();
        config.field_orders.clear();
        if q.providers.len() > PROVIDERS.len()
            || q.providers
                .iter()
                .any(|provider| !PROVIDERS.contains(&provider.as_str()))
            || q.providers
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                != q.providers.len()
        {
            return Err(invalid("手动搜索请选择有效且不重复的资料源。"));
        }
        let selected = q
            .providers
            .iter()
            .cloned()
            .collect::<std::collections::HashSet<_>>();
        if !selected.is_empty() {
            for source in &mut config.sources {
                source.enabled = selected.contains(&source.provider);
            }
        }
        snapshot.metadata_snapshot = Some(config);
    }
    let b = &snapshot;
    if q.providers.len() > PROVIDERS.len()
        || q.providers
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            != q.providers.len()
    {
        return Err(invalid("最多选择五个不同的资料来源。"));
    }
    let enabled = get(b)?.enabled();
    if q.providers.iter().any(|p| !enabled.contains(p)) {
        return Err(invalid("该资料源已关闭，请在元数据设置中启用。"));
    }
    let providers = enabled
        .into_iter()
        .filter(|p| q.providers.is_empty() || q.providers.contains(p))
        .collect::<Vec<_>>();
    let mut result = vec![];
    let mut failure = None;
    let mut warnings = vec![];
    let fetched = std::thread::scope(|scope| {
        let jobs = providers
            .into_iter()
            .map(|provider| {
                let label = provider.clone();
                (
                    label,
                    scope.spawn(move || {
                        b.ensure_search_active()?;
                        if let Some(id) = &b.import_batch {
                            import_metadata::batch_config(b, id)?;
                        }
                        search_one(
                            b,
                            &SearchMetadataRequest {
                                manual: false,
                                batch_id: None,
                                query: q.query.clone(),
                                providers: vec![provider],
                                cache: q.cache,
                            },
                        )
                    }),
                )
            })
            .collect::<Vec<_>>();
        jobs.into_iter()
            .map(|(provider, job)| {
                (
                    provider,
                    job.join()
                        .unwrap_or_else(|_| Err(invalid("刮削来源任务异常。"))),
                )
            })
            .collect::<Vec<_>>()
    });
    b.ensure_search_active()?;
    if let Some(id) = &b.import_batch {
        import_metadata::batch_config(b, id)?;
    }
    for (provider, items) in fetched {
        match items {
            Ok(items) => result.extend(items),
            Err(e) => {
                warnings.push(source_warning(&provider, &e));
                failure = Some(e);
            }
        }
    }
    Ok(SearchReport {
        candidates: result,
        warnings,
        failure,
    })
}
fn exact(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub(crate) fn prefer_fresh_fields(
    orders: &mut std::collections::BTreeMap<String, Vec<String>>,
    accepted: &[String],
    previous: &[crate::domain::models::SourcedField],
    current: &[crate::domain::models::SourcedField],
) {
    for (group, order) in orders {
        let fresh = order.iter().filter(|provider| {
            accepted.contains(provider) && current.iter().any(|field| {
                !field.manually_edited
                    && &field.provider == *provider
                    && field_group(&field.field) == group
                    // A refreshed URL does not mean its image downloaded successfully.
                    && (group != "cover" || field.field == "cover_path")
                    && serde_json::from_str::<String>(&field.value).is_ok_and(|v| !v.trim().is_empty())
                    && !previous.iter().any(|old| old.provider == field.provider && old.field == field.field && old.remote_id == field.remote_id && old.value == field.value && old.fetched_at == field.fetched_at)
            })
        }).cloned().collect::<Vec<_>>();
        if !fresh.is_empty() {
            *order = fresh;
        }
    }
}
pub(crate) fn needs_cover(b: &Backend, game: &str, provider: &str) -> Result<bool> {
    if !b.metadata_supplement {
        return Ok(true);
    }
    let detail = b.database()?.get_game(game)?;
    let Some(path) = detail.summary.cover_url.as_deref() else {
        return Ok(true);
    };
    if import_metadata::validate_cover(b, path).is_err() {
        return Ok(true);
    }
    let order = b
        .database()?
        .metadata_field_orders(game)?
        .remove("cover")
        .unwrap_or_default();
    if !order.iter().any(|p| p == provider) {
        return Ok(false);
    }
    let incoming = order.iter().position(|p| p == provider).unwrap_or(99);
    let owners = detail
        .metadata
        .iter()
        .filter(|f| {
            f.field == "cover_path"
                && serde_json::from_str::<String>(&f.value).ok().as_deref() == Some(path)
        })
        .collect::<Vec<_>>();
    if owners
        .iter()
        .any(|f| f.manually_edited || f.provider == "manual")
    {
        return Ok(false);
    }
    Ok(owners
        .iter()
        .filter_map(|f| order.iter().position(|p| p == &f.provider))
        .min()
        .is_none_or(|rank| incoming < rank))
}
pub(crate) fn apply(b: &Backend, q: &ConfirmMetadataMatchRequest) -> Result<MatchResult> {
    match q.provider.as_str() {
        "bangumi" => bangumi::confirm_metadata(b, q),
        "hikarinagi" => hikarinagi::confirm(b, q),
        "ymgal" => ymgal::confirm(b, q),
        "kun" => kun::confirm(b, q),
        "vndb" => vndb::confirm(b, q),
        _ => Err(invalid("未知资料来源。")),
    }
}
/// Explicit binding establishes identity. Other sources need one exact title/alias match.
/// A Steam import owns only its title and cover, so it always runs the ordered source flow.
pub fn confirm(b: &Backend, q: &ConfirmMetadataMatchRequest) -> Result<MatchResult> {
    if q.provider == "steam" {
        return confirm_erased(b, q, &mut apply, &mut search_one, !cfg!(test), true);
    }
    let detail = b.database()?.get_game(&q.game_id)?;
    if q.provider == "hikarinagi"
        && (detail
            .metadata
            .iter()
            .any(|f| f.provider == "steam" && f.field == "title")
            || detail
                .summary
                .installations
                .iter()
                .any(|i| matches!(i.source, crate::domain::protocol::InstallSource::Steam)))
    {
        super::steam::bind_community(b, &q.game_id, &q.remote_id)?;
        return Ok(MatchResult {
            game_id: q.game_id.clone(),
            provider: q.provider.clone(),
            remote_id: q.remote_id.clone(),
            matched_at: now(),
            translation_message: None,
            supplementation_message: Some(
                "已关联 Hikarinagi 安利墙；Steam 主资料保持优先。".into(),
            ),
            cover_message: None,
        });
    }
    confirm_with(b, q, apply, search_one, !cfg!(test), false)
}
pub(crate) fn confirm_selection(
    b: &Backend,
    q: &ConfirmMetadataMatchRequest,
) -> Result<MatchResult> {
    let mut scope = b.clone();
    scope.metadata_field_selection = true;
    confirm_with(&scope, q, apply, search_one, !cfg!(test), false)
}
fn confirm_with(
    b: &Backend,
    q: &ConfirmMetadataMatchRequest,
    mut apply: impl FnMut(&Backend, &ConfirmMetadataMatchRequest) -> Result<MatchResult>,
    mut search_one: impl FnMut(&Backend, &SearchMetadataRequest) -> Result<Vec<MetadataCandidate>>,
    supplement: bool,
    from_steam: bool,
) -> Result<MatchResult> {
    confirm_erased(b, q, &mut apply, &mut search_one, supplement, from_steam)
}
type ApplySource<'a> =
    dyn FnMut(&Backend, &ConfirmMetadataMatchRequest) -> Result<MatchResult> + 'a;
type SearchSource<'a> =
    dyn FnMut(&Backend, &SearchMetadataRequest) -> Result<Vec<MetadataCandidate>> + 'a;
fn confirm_erased(
    b: &Backend,
    q: &ConfirmMetadataMatchRequest,
    apply: &mut ApplySource<'_>,
    search_one: &mut SearchSource<'_>,
    supplement: bool,
    from_steam: bool,
) -> Result<MatchResult> {
    b.database()?.ensure_metadata_unlocked(&q.game_id)?;
    let config = get(b)?;
    if q.manual && !PROVIDERS.contains(&q.provider.as_str()) {
        return Err(invalid("未知资料来源。"));
    }
    let enabled = config.enabled();
    // A Steam import already owns the game's identity, so no source has to be enabled.
    if !from_steam
        && !q.manual
        && !enabled.contains(&q.provider)
        && !(config.scraper == "mixed" && q.provider == "kun")
    {
        return Err(invalid("该资料源已关闭。"));
    }
    let mut staged_db = Database::in_memory()?;
    let expected = {
        let db = b.database()?;
        let expected = serde_json::to_string(&db.get_game(&q.game_id)?.metadata)
            .map_err(|_| invalid("资料状态无效。"))?;
        staged_db.restore_verified_snapshot(&db)?;
        expected
    };
    let mut original = Database::in_memory()?;
    original.restore_verified_snapshot(&staged_db)?;
    let cache_before = staged_db.metadata_cache_snapshot()?;
    let mut stage = b.clone();
    stage.db = Arc::new(Mutex::new(staged_db));
    stage.metadata_snapshot = Some(config.clone());
    stage.app_settings_snapshot = Some(app_settings::get(b)?);
    // A Steam import keeps its store name at the front of the saved order.
    let priority = if from_steam {
        let mut order = vec!["steam".to_owned()];
        order.extend(enabled.iter().cloned());
        order
    } else {
        enabled.clone()
    };
    if !b.metadata_field_selection {
        stage
            .database()?
            .delete_setting(&format!("metadata.override_groups.{}", q.game_id))?;
    }
    // Materialize the old policy before replacing the global fallback, so
    // empty field lists continue to resolve their preserved source records.
    if config.orders().values().any(Vec::is_empty) {
        stage
            .database()?
            .set_metadata_field_orders(&q.game_id, &original.metadata_field_orders(&q.game_id)?)?;
    }
    stage
        .database()?
        .set_metadata_priority(&q.game_id, &priority)?;
    stage
        .database()?
        .set_metadata_field_orders(&q.game_id, &config.orders())?;
    let previous_detail = stage.database()?.get_game(&q.game_id)?;
    let fallback_title = previous_detail.summary.title;
    let previous = previous_detail.metadata;
    let is_title = |field: &str| {
        matches!(
            field,
            "title" | "title_zh" | "title_en" | "title_ja" | "title_alt"
        )
    };
    let mut aliases = q
        .title_hint
        .iter()
        .filter(|s| !s.trim().is_empty() && s.chars().count() <= 200 && !s.contains('\\'))
        .cloned()
        .collect::<Vec<_>>();
    if aliases.is_empty() && !q.manual && fallback_title.chars().count() <= 200 {
        aliases.push(fallback_title);
    }
    let mut accepted = Vec::<String>::new();
    let mut result: Option<MatchResult> = None;
    let mut failure = None;
    let mut warnings = vec![];
    let mut skipped = Vec::<String>::new();
    let mut providers = if supplement {
        enabled.clone()
    } else {
        vec![q.provider.clone()]
    };
    // A manual candidate confirms identity, not field precedence. It can be
    // fetched explicitly even when excluded from the configured field lists.
    if q.manual && !providers.contains(&q.provider) {
        providers.insert(0, q.provider.clone());
    }
    let mut parallel = if supplement && !cfg!(test) && config.scraper == "mixed" {
        let same_work = previous
            .iter()
            .find(|f| f.provider == q.provider && f.remote_id.is_some())
            .map(|f| f.remote_id.as_deref() == Some(q.remote_id.as_str()))
            .unwrap_or_else(|| {
                previous
                    .iter()
                    .filter(|f| is_title(&f.field))
                    .filter_map(|f| serde_json::from_str::<String>(&f.value).ok())
                    .any(|title| aliases.iter().any(|alias| exact(alias) == exact(&title)))
            });
        if same_work {
            aliases.extend(
                previous
                    .iter()
                    .filter(|f| is_title(&f.field))
                    .filter_map(|f| serde_json::from_str::<String>(&f.value).ok()),
            );
            aliases.sort();
            aliases.dedup();
        }
        let mut anchors =
            std::collections::BTreeMap::from([(q.provider.clone(), q.remote_id.clone())]);
        if same_work {
            for field in &previous {
                if field.provider != q.provider && !field.manually_edited {
                    if let Some(remote) = &field.remote_id {
                        anchors
                            .entry(field.provider.clone())
                            .or_insert_with(|| remote.clone());
                    }
                }
            }
        }
        let plan = metadata_identity::resolve(&stage, anchors, aliases.clone(), &providers)?;
        warnings.extend(plan.warnings);
        aliases = plan.aliases;
        Some(metadata_parallel::gather(
            &stage,
            &providers,
            |worker, provider| {
                let Some(remote) = plan.bindings.get(provider) else {
                    return (None, Err(missing()));
                };
                let request = ConfirmMetadataMatchRequest {
                    manual: false,
                    title_hint: None,
                    game_id: q.game_id.clone(),
                    provider: provider.into(),
                    remote_id: remote.clone(),
                };
                let mut worker = worker.clone();
                if let Some(deadline) = plan.budgets.get(provider) {
                    let deadline = std::time::Instant::now() + *deadline;
                    worker.metadata_deadline = Some(
                        worker
                            .metadata_deadline
                            .map_or(deadline, |d| d.min(deadline)),
                    );
                }
                (
                    Some(remote.clone()),
                    worker
                        .ensure_search_active()
                        .and_then(|_| self::apply(&worker, &request)),
                )
            },
        )?)
    } else {
        None
    };
    for provider in providers {
        let mut task_orders = config.orders();
        for order in task_orders.values_mut() {
            order.retain(|p| !skipped.contains(p));
        }
        stage
            .database()?
            .set_metadata_field_orders(&q.game_id, &task_orders)?;
        let mut source_stage = source_scope(&stage, &provider)?;
        if let Some(id) = &stage.import_batch {
            import_metadata::batch_config(&stage, id)?;
        }
        let mut selection_failed = false;
        let selected = if let Some(outcomes) = &parallel {
            if let Some(Err(e)) = outcomes
                .get(&provider)
                .filter(|o| o.remote.is_none())
                .map(|o| &o.result)
            {
                warnings.push(source_warning(&provider, e));
                selection_failed = true;
                failure = Some(e.clone());
            }
            outcomes
                .get(&provider)
                .and_then(|o| o.remote.as_ref())
                .map(|remote| ConfirmMetadataMatchRequest {
                    manual: false,
                    title_hint: None,
                    game_id: q.game_id.clone(),
                    provider: provider.clone(),
                    remote_id: remote.clone(),
                })
        } else if provider == q.provider {
            Some(ConfirmMetadataMatchRequest {
                manual: false,
                title_hint: None,
                game_id: q.game_id.clone(),
                provider: provider.clone(),
                remote_id: q.remote_id.clone(),
            })
        } else {
            let same_work = previous
                .iter()
                .filter(|f| is_title(&f.field))
                .filter_map(|f| serde_json::from_str::<String>(&f.value).ok())
                .any(|title| aliases.iter().any(|alias| exact(alias) == exact(&title)));
            let mut selected = previous
                .iter()
                .find(|f| same_work && f.provider == provider && f.remote_id.is_some())
                .map(|f| ConfirmMetadataMatchRequest {
                    manual: false,
                    title_hint: None,
                    game_id: q.game_id.clone(),
                    provider: provider.clone(),
                    remote_id: f.remote_id.clone().unwrap(),
                });
            for alias in &aliases {
                if selected.is_some() {
                    break;
                }
                match search_one(
                    &source_stage,
                    &SearchMetadataRequest {
                        manual: false,
                        batch_id: None,
                        query: alias.clone(),
                        providers: vec![provider.clone()],
                        cache: false,
                    },
                ) {
                    Ok(items) => {
                        let mut exact_matches = items
                            .into_iter()
                            .filter(|c| {
                                c.confidence >= 0.9
                                    && aliases.iter().any(|a| {
                                        exact(a) == exact(&c.title)
                                            || c.subtitle
                                                .as_ref()
                                                .is_some_and(|t| exact(a) == exact(t))
                                    })
                            })
                            .collect::<Vec<_>>();
                        exact_matches.sort_by(|a, b| a.remote_id.cmp(&b.remote_id));
                        exact_matches.dedup_by(|a, b| a.remote_id == b.remote_id);
                        if exact_matches.len() == 1 {
                            let candidate = exact_matches.remove(0);
                            selected = Some(ConfirmMetadataMatchRequest {
                                manual: false,
                                title_hint: None,
                                game_id: q.game_id.clone(),
                                provider: provider.clone(),
                                remote_id: candidate.remote_id,
                            });
                            break;
                        }
                    }
                    Err(e) => {
                        warnings.push(source_warning(&provider, &e));
                        selection_failed = true;
                        failure = Some(e);
                        break;
                    }
                }
            }
            selected
        };
        let Some(selected) = selected else {
            skipped.push(provider.clone());
            if !selection_failed {
                warnings.push(format!("{provider}：未找到唯一的同作品匹配，未补充资料。"));
            }
            continue;
        };
        let before = stage.database()?.metadata_binding_revision(
            &q.game_id,
            &provider,
            &selected.remote_id,
        )?;
        // Covers obey the same source order and preserve manual fields as text.
        source_stage.metadata_supplement = true;
        let fetched = if let Some(outcomes) = &mut parallel {
            metadata_parallel::merge(
                &stage,
                &q.game_id,
                &provider,
                outcomes.remove(&provider).ok_or_else(missing)?,
            )
        } else {
            apply(&source_stage, &selected)
        };
        let after = stage.database()?.metadata_binding_revision(
            &q.game_id,
            &provider,
            &selected.remote_id,
        )?;
        let fresh = !after.is_empty() && after != before;
        let fetched = match fetched {
            Ok(r) => r,
            Err(e) if fresh => {
                warnings.push(format!(
                    "{} 已获取资料已保留。",
                    source_warning(&provider, &e)
                ));
                MatchResult {
                    game_id: q.game_id.clone(),
                    provider: provider.clone(),
                    remote_id: selected.remote_id.clone(),
                    matched_at: now(),
                    translation_message: None,
                    supplementation_message: None,
                    cover_message: None,
                }
            }
            Err(e) => {
                warnings.push(source_warning(&provider, &e));
                failure = Some(e);
                skipped.push(provider.clone());
                continue;
            }
        };
        if let Some(message) = &fetched.supplementation_message {
            warnings.push(message.clone());
        }
        let detail = stage.database()?.get_game(&q.game_id)?;
        let titles = detail
            .metadata
            .iter()
            .filter(|f| f.provider == provider && !f.manually_edited && is_title(&f.field))
            .filter_map(|f| serde_json::from_str::<String>(&f.value).ok())
            .collect::<Vec<_>>();
        if accepted.is_empty() {
            let same_identity = previous
                .iter()
                .filter(|f| !f.manually_edited && is_title(&f.field))
                .filter_map(|f| serde_json::from_str::<String>(&f.value).ok())
                .any(|old| titles.iter().any(|new| exact(&old) == exact(new)));
            if !same_identity {
                let mut old_providers = previous
                    .iter()
                    .filter(|f| {
                        !f.manually_edited
                            && f.provider != provider
                            && !matches!(f.provider.as_str(), "hikarifield" | "steam")
                    })
                    .map(|f| f.provider.clone())
                    .collect::<Vec<_>>();
                old_providers.sort();
                old_providers.dedup();
                for old in old_providers {
                    stage.database()?.unbind_metadata(&q.game_id, &old)?;
                }
            }
        }
        aliases.extend(titles.into_iter().filter(|s| !s.trim().is_empty()));
        aliases.sort();
        aliases.dedup();
        accepted.push(provider);
        if result.is_none() {
            result = Some(fetched);
        }
    }
    let mut result = match result {
        Some(result) => result,
        // A Steam import keeps its Steam name and cover when no source matched.
        None if from_steam => MatchResult {
            game_id: q.game_id.clone(),
            provider: "steam".into(),
            remote_id: q.remote_id.clone(),
            matched_at: now(),
            translation_message: None,
            supplementation_message: None,
            cover_message: None,
        },
        None => {
            let mut error = failure.unwrap_or_else(missing);
            if !warnings.is_empty() {
                error.1 = "所有选中来源均未获取到可用资料，原有资料已保留。";
            }
            return Err(error);
        }
    };
    let refreshed = stage.database()?.get_game(&q.game_id)?;
    let mut final_orders = config.orders();
    prefer_fresh_fields(&mut final_orders, &accepted, &previous, &refreshed.metadata);
    stage
        .database()?
        .set_metadata_field_orders(&q.game_id, &final_orders)?;
    let detail = stage.database()?.get_game(&q.game_id)?;
    result.cover_message = Some(
        if detail
            .summary
            .cover_url
            .as_deref()
            .is_some_and(|p| import_metadata::validate_cover(&stage, p).is_ok())
        {
            "封面已缓存。".into()
        } else {
            "资料已绑定；封面未获取，请重新匹配重试。".into()
        },
    );
    result.supplementation_message = (!warnings.is_empty()).then(|| warnings.join("；"));
    let tag_limit = app_settings::get(&stage)?.tag_limit;
    stage.database()?.limit_source_tags(&q.game_id, tag_limit)?;
    if !cfg!(test) {
        super::translation::complete(&stage, q, &mut result);
    }

    if let Some(id) = &stage.import_batch {
        import_metadata::batch_config(&stage, id)?;
    }
    if config.orders().values().any(Vec::is_empty) {
        let selected = config
            .orders()
            .into_iter()
            .filter_map(|(field, order)| (!order.is_empty()).then_some(field))
            .collect::<Vec<_>>();
        stage
            .database()?
            .retain_metadata_groups(&q.game_id, &original, &selected)?;
    }
    if !cfg!(test) {
        super::showroom_art::prefetch(&stage, &q.game_id)?;
    }
    b.ensure_search_active()?;
    if let Some(id) = &stage.import_batch {
        import_metadata::batch_config(&stage, id)?;
    }
    b.database()?.commit_metadata_refresh_with_cache(
        &q.game_id,
        &expected,
        &*stage.database()?,
        &priority,
        Some(&cache_before),
    )?;
    Ok(result)
}

#[cfg(test)]
mod tests;
