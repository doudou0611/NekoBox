//! Platform titles resolve supplementary Catalog identity without rewriting library metadata.
use super::*;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Input {
    anchors: BTreeMap<String, String>,
    platforms: BTreeMap<String, String>,
    titles: Vec<String>,
}
impl Input {
    pub(crate) fn artwork(b: &Backend, game: &str) -> Result<Self> {
        let mut input = Self::read(b, game)?;
        if input.anchors.is_empty() && input.titles.is_empty() {
            // Only matched source titles may resolve an otherwise unbound game;
            // folder names and manually edited display aliases are not identity.
            for field in b.database()?.get_game(game)?.metadata.iter().filter(|f| {
                !f.manually_edited
                    && f.remote_id.is_some()
                    && ["hikarinagi", "ymgal", "vndb", "bangumi", "kun"]
                        .contains(&f.provider.as_str())
                    && ["title", "title_ja", "title_zh", "title_en"].contains(&f.field.as_str())
            }) {
                if let Ok(title) = serde_json::from_str::<String>(&field.value) {
                    if !title.trim().is_empty() {
                        input.titles.push(title.trim().to_owned());
                    }
                }
            }
            input.titles.sort();
            input.titles.dedup();
        }
        Ok(input)
    }
    pub(crate) fn vndb_id(&self) -> Option<&str> {
        self.anchors.get("vndb").map(String::as_str)
    }
    pub(crate) fn resolve_artwork(
        &self,
        b: &Backend,
        game: &str,
        refresh: bool,
    ) -> Result<BTreeMap<String, String>> {
        self.resolve_checked(b, game, refresh, true, |scope, anchors, titles| {
            kun::identity_lookup(scope, anchors, titles, refresh)
        })
    }
    pub(crate) fn read(b: &Backend, game: &str) -> Result<Self> {
        let mut anchors = kun_ratings::anchors(b, game)?;
        let detail = b.database()?.get_game(game)?;
        let mut platforms = BTreeMap::new();
        let mut titles = Vec::new();
        for field in detail.metadata.iter().filter(|f| {
            !f.manually_edited
                && ["steam", "hikarifield"].contains(&f.provider.as_str())
                && ["title", "title_zh", "title_ja", "title_en"].contains(&f.field.as_str())
        }) {
            let Some(remote) = field.remote_id.as_ref() else {
                continue;
            };
            if let Some(old) = platforms.insert(field.provider.clone(), remote.clone()) {
                if old != *remote {
                    return Err(invalid("平台名称来自多个作品，请先确认作品身份。"));
                }
            }
            if let Ok(title) = serde_json::from_str::<String>(&field.value) {
                if !title.trim().is_empty() {
                    titles.push(title.trim().to_owned());
                }
            }
        }
        if let Some(steam) = platforms.get("steam") {
            if anchors.get("steam").is_some_and(|id| id != steam) {
                return Err(invalid("Steam 名称与安装记录的作品 ID 不一致。"));
            }
            anchors.insert("steam".into(), steam.clone());
        }
        titles.sort();
        titles.dedup();
        Ok(Self {
            anchors,
            platforms,
            titles,
        })
    }
    pub(crate) fn key(&self) -> String {
        serde_json::to_string(self).unwrap()
    }
    pub(crate) fn steam_id(&self) -> Option<&str> {
        self.anchors.get("steam").map(String::as_str)
    }
    pub(crate) fn is_platform(&self) -> bool {
        !self.platforms.is_empty()
    }
    pub(crate) fn resolve(
        &self,
        b: &Backend,
        game: &str,
        refresh: bool,
    ) -> Result<BTreeMap<String, String>> {
        self.resolve_with(b, game, refresh, |scope, anchors, titles| {
            kun::identity_lookup(scope, anchors, titles, refresh)
        })
    }
    fn resolve_with(
        &self,
        b: &Backend,
        game: &str,
        refresh: bool,
        lookup: impl Fn(&Backend, &BTreeMap<String, String>, &[String]) -> Result<Option<Value>>,
    ) -> Result<BTreeMap<String, String>> {
        self.resolve_checked(b, game, refresh, false, lookup)
    }
    fn resolve_checked(
        &self,
        b: &Backend,
        game: &str,
        refresh: bool,
        artwork: bool,
        lookup: impl Fn(&Backend, &BTreeMap<String, String>, &[String]) -> Result<Option<Value>>,
    ) -> Result<BTreeMap<String, String>> {
        if self.anchors.contains_key("kun")
            || (!artwork && !self.is_platform())
            || self.titles.is_empty()
        {
            return Ok(self.anchors.clone());
        }
        // Summary, character roster and reviews may open together. Share one identity lookup.
        static LOOKUP: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _lock = LOOKUP.lock().map_err(|_| invalid("作品关联队列不可用。"))?;
        let key = format!("platform-catalog:v1:{}", self.key());
        let cached = b
            .database()?
            .metadata_cache_response("kun", &key)?
            .and_then(|(raw, at)| {
                serde_json::from_str::<Option<Value>>(&raw)
                    .ok()
                    .map(|work| (work, at))
            });
        if !refresh {
            if let Some((work, at)) = &cached {
                // Positive mappings remain usable offline. Retry absent entries the next day.
                let recent = chrono::DateTime::parse_from_rfc3339(at).is_ok_and(|at| {
                    (chrono::Utc::now() - at.with_timezone(&chrono::Utc)).num_seconds() < 86400
                });
                if work.is_some() || recent {
                    return self.links(work.as_ref());
                }
            }
        }
        let scope = metadata_sources::source_scope(b, "kun")?;
        let result = (|| {
            if !self.anchors.is_empty() {
                if let Some(work) = lookup(&scope, &self.anchors, &self.titles)? {
                    return Ok(Some(work));
                }
            }
            // Store names are authoritative search terms; only a unique exact title match is accepted.
            let mut found = BTreeMap::new();
            for title in &self.titles {
                if let Some(work) = lookup(&scope, &BTreeMap::new(), std::slice::from_ref(title))? {
                    self.links(Some(&work))?;
                    let id = work["id"].as_str().unwrap_or_default().to_owned();
                    found.insert(id, work);
                }
            }
            if found.len() > 1 {
                return Err(ServiceError(
                    ErrorCode::Conflict,
                    "平台名称对应多个 Catalog 作品，请先确认资料匹配。",
                ));
            }
            Ok(found.into_values().next())
        })();
        if (if artwork {
            Self::artwork(b, game)?
        } else {
            Self::read(b, game)?
        }) != *self
        {
            return Err(ServiceError(
                ErrorCode::Cancelled,
                "平台名称或作品绑定已变化，请重新加载资料。",
            ));
        }
        match result {
            Ok(work) => {
                let links = self.links(work.as_ref())?;
                b.database()?.save_metadata_cache(
                    "kun",
                    &key,
                    Some(&serde_json::to_string(&work).unwrap()),
                    "success",
                    None,
                    &now(),
                )?;
                Ok(links)
            }
            Err(e) if !matches!(e.0, ErrorCode::Conflict | ErrorCode::Cancelled) => {
                if let Some((Some(work), _)) = cached {
                    self.links(Some(&work))
                } else {
                    Err(e)
                }
            }
            Err(e) => Err(e),
        }
    }
    fn links(&self, work: Option<&Value>) -> Result<BTreeMap<String, String>> {
        let mut anchors = self.anchors.clone();
        let Some(work) = work else { return Ok(anchors) };
        let remote = work["id"].as_str().unwrap_or_default();
        if remote.is_empty()
            || remote.len() > 20
            || !remote.bytes().all(|c| c.is_ascii_digit())
            || !remote.bytes().any(|c| c != b'0')
            || work["medium"] != "galgame"
        {
            return Err(invalid("Catalog 作品标识无效。"));
        }
        let refs = work["refs"]
            .as_array()
            .ok_or(invalid("Catalog 来源关联格式无效。"))?;
        // A matching title never overrides an explicitly conflicting platform/source ID.
        for (source, id) in self.anchors.iter().chain(self.platforms.iter()) {
            let linked = refs
                .iter()
                .filter(|r| r["source"].as_str() == Some(source.as_str()))
                .collect::<Vec<_>>();
            if !linked.is_empty()
                && !linked
                    .iter()
                    .any(|r| r["external_id"].as_str() == Some(id.as_str()))
            {
                return Err(ServiceError(
                    ErrorCode::Conflict,
                    "Catalog 关联与已有平台作品 ID 冲突，未采用补充资料。",
                ));
            }
        }
        anchors.insert("kun".into(), remote.into());
        Ok(anchors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn artwork_can_resolve_matched_nonplatform_titles_without_rewriting_the_game() {
        let (b, game, root) = library("hikarinagi");
        let input = Input::artwork(&b, &game).unwrap();
        assert!(input.anchors.is_empty());
        assert_eq!(input.titles, ["平台原始名称"]);
        let before = b.database().unwrap().get_game(&game).unwrap().summary.title;
        let work = serde_json::json!({"id":"517","medium":"galgame","refs":[{"source":"vndb","external_id":"v31813"}]});
        let links = input
            .resolve_checked(&b, &game, false, true, |_, anchors, titles| {
                assert!(anchors.is_empty());
                assert_eq!(titles, ["平台原始名称"]);
                Ok(Some(work.clone()))
            })
            .unwrap();
        assert_eq!(links.get("kun").map(String::as_str), Some("517"));
        assert_eq!(
            b.database().unwrap().get_game(&game).unwrap().summary.title,
            before
        );
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    fn library(provider: &str) -> (Backend, String, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("neko-platform-catalog-{}", id()));
        let b = Backend::open(root.clone()).unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                "/fixture/platform-catalog",
                "local folder",
                None,
                crate::domain::protocol::InstallSource::Manual,
                &[],
                "fixture",
            )
            .unwrap();
        b.database()
            .unwrap()
            .apply_remote_fields(
                &game,
                provider,
                "123",
                &[
                    ("title".into(), "平台原始名称".into()),
                    ("description".into(), "平台简介".into()),
                ],
                &[],
                &now(),
                true,
            )
            .unwrap();
        (b, game, root)
    }
    fn work() -> Value {
        serde_json::json!({"object":"work","medium":"galgame","id":"517","refs":[{"source":"vndb","external_id":"v31813"}],"display_name":"平台原始名称"})
    }
    #[test]
    fn both_platforms_resolve_names_reuse_offline_mapping_and_preserve_fields() {
        for provider in ["steam", "hikarifield"] {
            let (b, game, root) = library(provider);
            let before =
                serde_json::to_value(b.database().unwrap().get_game(&game).unwrap()).unwrap();
            let input = Input::read(&b, &game).unwrap();
            let links = input
                .resolve_with(&b, &game, false, |_, anchors, titles| {
                    assert_eq!(titles, &["平台原始名称"]);
                    Ok(anchors.is_empty().then(work))
                })
                .unwrap();
            assert_eq!(links["kun"], "517");
            let offline = input
                .resolve_with(&b, &game, false, |_, _, _| {
                    panic!("cached identity must not fetch")
                })
                .unwrap();
            assert_eq!(links, offline);
            assert_eq!(
                before,
                serde_json::to_value(b.database().unwrap().get_game(&game).unwrap()).unwrap()
            );
            let stale = input
                .resolve_with(&b, &game, true, |_, _, _| {
                    Err(ServiceError(ErrorCode::NetworkUnavailable, "offline"))
                })
                .unwrap();
            assert_eq!(stale, links);
            drop(b);
            std::fs::remove_dir_all(root).unwrap();
        }
    }
    #[test]
    fn exact_reference_takes_precedence_and_conflicting_reference_is_rejected() {
        let (b, game, root) = library("steam");
        let input = Input::read(&b, &game).unwrap();
        let links = input
            .resolve_with(&b, &game, false, |_, anchors, _| {
                assert_eq!(anchors["steam"], "123");
                let mut work = work();
                work["refs"] = serde_json::json!([{"source":"steam","external_id":"123"}]);
                Ok(Some(work))
            })
            .unwrap();
        assert_eq!(links["kun"], "517");
        let err = input
            .resolve_with(&b, &game, true, |_, _, _| {
                let mut work = work();
                work["refs"] = serde_json::json!([{"source":"steam","external_id":"999"}]);
                Ok(Some(work))
            })
            .unwrap_err();
        assert_eq!(err.0, ErrorCode::Conflict);
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn no_match_is_cached_and_refresh_can_retry_without_changing_native_title() {
        let (b, game, root) = library("hikarifield");
        let input = Input::read(&b, &game).unwrap();
        assert!(input
            .resolve_with(&b, &game, false, |_, _, _| Ok(None))
            .unwrap()
            .is_empty());
        assert!(input
            .resolve_with(&b, &game, false, |_, _, _| panic!(
                "empty match should be cached"
            ))
            .unwrap()
            .is_empty());
        assert_eq!(
            input
                .resolve_with(&b, &game, true, |_, _, _| Ok(Some(work())))
                .unwrap()["kun"],
            "517"
        );
        assert_eq!(
            b.database().unwrap().get_game(&game).unwrap().summary.title,
            "平台原始名称"
        );
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn changed_platform_title_cancels_late_lookup_and_does_not_reuse_mapping() {
        let (b, game, root) = library("hikarifield");
        let input = Input::read(&b, &game).unwrap();
        let err = input
            .resolve_with(&b, &game, false, |_, _, _| {
                b.database()
                    .unwrap()
                    .apply_remote_fields(
                        &game,
                        "hikarifield",
                        "123",
                        &[("title".into(), "新的平台名称".into())],
                        &[],
                        &now(),
                        true,
                    )
                    .unwrap();
                Ok(Some(work()))
            })
            .unwrap_err();
        assert_eq!(err.0, ErrorCode::Cancelled);
        let changed = Input::read(&b, &game).unwrap();
        assert_ne!(changed.key(), input.key());
        assert!(changed
            .resolve_with(&b, &game, false, |_, _, _| Ok(None))
            .unwrap()
            .is_empty());
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn different_catalog_works_for_two_platform_titles_are_not_merged() {
        let (b, game, root) = library("hikarifield");
        b.database()
            .unwrap()
            .apply_remote_fields(
                &game,
                "steam",
                "123",
                &[("title".into(), "Steam name".into())],
                &[],
                &now(),
                true,
            )
            .unwrap();
        let input = Input::read(&b, &game).unwrap();
        let err = input
            .resolve_with(&b, &game, false, |_, anchors, titles| {
                if !anchors.is_empty() {
                    return Ok(None);
                }
                let mut work = work();
                if titles[0] == "Steam name" {
                    work["id"] = "999".into();
                }
                Ok(Some(work))
            })
            .unwrap_err();
        assert_eq!(err.0, ErrorCode::Conflict);
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
}
