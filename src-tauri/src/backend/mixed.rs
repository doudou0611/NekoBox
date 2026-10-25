//! Per-game field selection shares the same Mixed policy as automatic imports.
use super::*;
use crate::domain::{models::MatchResult, requests::ConfirmMetadataMatchRequest};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
#[derive(Deserialize)]
pub struct Request {
    #[serde(default)]
    pub background_art: Option<super::showroom_art::Policy>,
    pub game_id: String,
    pub provider: String,
    pub remote_id: String,
    pub title_hint: Option<String>,
    /// Missing groups stay untouched. Orders are local to this one scrape.
    pub field_orders: BTreeMap<String, Vec<String>>,
}
pub fn confirm(b: &Backend, q: Request) -> Result<MatchResult> {
    confirm_with(b, q, metadata_sources::confirm_selection)
}
fn confirm_with(
    b: &Backend,
    q: Request,
    fetch: impl FnOnce(&Backend, &ConfirmMetadataMatchRequest) -> Result<MatchResult>,
) -> Result<MatchResult> {
    if q.field_orders.is_empty()
        || q.field_orders.iter().any(|(f, o)| {
            !metadata_sources::FIELDS.contains(&f.as_str())
                || o.is_empty()
                || o.len() > metadata_sources::PROVIDERS.len()
                || o.iter()
                    .any(|p| !metadata_sources::PROVIDERS.contains(&p.as_str()))
                || o.iter().collect::<BTreeSet<_>>().len() != o.len()
        })
        || !metadata_sources::PROVIDERS.contains(&q.provider.as_str())
    {
        return Err(invalid("请选择有效的资料字段与来源。"));
    }
    b.database()?.ensure_metadata_unlocked(&q.game_id)?;
    let configured = metadata_sources::get(b)?;
    let detail = b.database()?.get_game(&q.game_id)?;
    let expected =
        serde_json::to_string(&detail.metadata).map_err(|_| invalid("资料状态无效。"))?;
    let mut original = Database::in_memory()?;
    original.restore_verified_snapshot(&*b.database()?)?;
    let previous_orders = original.metadata_field_orders(&q.game_id)?;
    let previous_overrides: Vec<String> = original
        .setting(&format!("metadata.override_groups.{}", q.game_id))?
        .unwrap_or_default();
    let cache_before = original.metadata_cache_snapshot()?;
    let mut orders = previous_orders.clone();
    let mut providers = BTreeSet::from([q.provider.clone()]);
    for (field, order) in &q.field_orders {
        let order = order.clone();
        if order.is_empty() {
            return Err(invalid(
                "所选字段的 Mixed 顺序没有启用来源，请先配置来源或直接指定来源。",
            ));
        }
        providers.extend(order.iter().cloned());
        orders.insert(field.clone(), order);
    }
    let mut config = configured.clone();
    if let Some(policy) = q.background_art {
        policy.validate()?;
        config.background_art = policy;
    }
    config.scraper = "mixed".into();
    for source in &mut config.sources {
        source.enabled = providers.contains(&source.provider);
    }
    // Only the requested groups are fetched; the policy for other groups is restored below.
    config.field_orders = orders
        .iter()
        .filter_map(|(f, o)| {
            let allowed = o
                .iter()
                .filter(|p| metadata_sources::PROVIDERS.contains(&p.as_str()))
                .cloned()
                .collect::<Vec<_>>();
            (!allowed.is_empty()).then(|| (f.clone(), allowed))
        })
        .collect();
    let mut staged = Database::in_memory()?;
    staged.restore_verified_snapshot(&original)?;
    staged.clear_refresh_cache(&q.game_id)?;
    let mut temporary_overrides = previous_overrides.clone();
    temporary_overrides.extend(q.field_orders.keys().cloned());
    temporary_overrides.sort();
    temporary_overrides.dedup();
    staged.put_setting(
        &format!("metadata.override_groups.{}", q.game_id),
        &temporary_overrides,
    )?;
    let mut stage = b.clone();
    stage.db = Arc::new(Mutex::new(staged));
    stage.metadata_snapshot = Some(config);
    let mut result = fetch(
        &stage,
        &ConfirmMetadataMatchRequest {
            manual: false,
            title_hint: q.title_hint,
            game_id: q.game_id.clone(),
            provider: q.provider,
            remote_id: q.remote_id,
        },
    )?;
    let updated = stage.database()?.get_game(&q.game_id)?;
    let mut selected = vec![];
    let mut missing = vec![];
    for field in q.field_orders.keys() {
        let populated = updated.metadata.iter().any(|f| {
            metadata_sources::field_group(&f.field) == field
                && !f.manually_edited
                && orders[field].contains(&f.provider)
                && serde_json::from_str::<String>(&f.value).is_ok_and(|v| !v.trim().is_empty())
                && !detail.metadata.iter().any(|old| {
                    old.field == f.field
                        && old.provider == f.provider
                        && old.fetched_at == f.fetched_at
                        && old.value == f.value
                        && old.remote_id == f.remote_id
                })
        });
        if populated {
            selected.push(field.clone());
        } else {
            orders.insert(field.clone(), previous_orders[field].clone());
            missing.push(field.clone());
        }
    }
    stage
        .database()?
        .retain_metadata_groups(&q.game_id, &original, &selected)?;
    let mut overrides = previous_overrides;
    overrides.extend(selected.iter().cloned());
    overrides.sort();
    overrides.dedup();
    stage.database()?.put_setting(
        &format!("metadata.override_groups.{}", q.game_id),
        &overrides,
    )?;
    stage
        .database()?
        .set_metadata_field_orders(&q.game_id, &orders)?;
    b.database()?.commit_metadata_refresh_with_cache(
        &q.game_id,
        &expected,
        &*stage.database()?,
        &configured.enabled(),
        Some(&cache_before),
    )?;
    if !missing.is_empty() {
        result.supplementation_message = Some(format!(
            "{}{}未返回可用资料，已保留原值。",
            result
                .supplementation_message
                .map(|m| format!("{m}；"))
                .unwrap_or_default(),
            missing.join("、")
        ));
    }
    Ok(result)
}

#[derive(Deserialize)]
pub struct SearchRequest {
    pub query: String,
    pub field_orders: BTreeMap<String, Vec<String>>,
}
pub fn search(b: &Backend, q: SearchRequest) -> Result<metadata_sources::SearchReport> {
    let mut config = metadata_sources::get(b)?;
    config.scraper = "mixed".into();
    config.field_orders = q.field_orders;
    let providers = config
        .field_orders
        .values()
        .flatten()
        .cloned()
        .collect::<BTreeSet<_>>();
    for source in &mut config.sources {
        source.enabled = providers.contains(&source.provider);
    }
    config.validate()?;
    let mut scope = b.clone();
    scope.metadata_snapshot = Some(config);
    metadata_sources::search_report(
        &scope,
        &crate::domain::requests::SearchMetadataRequest {
            manual: false,
            batch_id: None,
            query: q.query,
            providers: vec![],
            cache: false,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (PathBuf, Backend, String) {
        let root = std::env::temp_dir().join(format!("neko-mixed-{}", id()));
        let b = Backend::open(root.clone()).unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                "C:/mixed-fixture",
                "mixed-fixture",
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
                "bangumi",
                "1",
                &[
                    ("title".into(), "Original Title".into()),
                    ("description".into(), "Original Summary".into()),
                    ("publisher".into(), "Original Publisher".into()),
                ],
                &[],
                "2020-01-01T00:00:00Z",
                true,
            )
            .unwrap();
        (root, b, game)
    }
    fn request(game: &str) -> Request {
        Request {
            background_art: None,
            game_id: game.into(),
            provider: "ymgal".into(),
            remote_id: "12".into(),
            title_hint: Some("Original Title".into()),
            field_orders: BTreeMap::from([(
                "description".into(),
                vec!["ymgal".into(), "bangumi".into()],
            )]),
        }
    }
    #[test]
    fn task_order_changes_only_selected_groups_and_never_global_preferences() {
        let (root, b, game) = fixture();
        let global = serde_json::to_value(metadata_sources::get(&b).unwrap()).unwrap();
        let mut task = request(&game);
        task.background_art = Some(super::super::showroom_art::Policy {
            cache_on_scrape: false,
            sources: vec!["kun".into()],
            ..Default::default()
        });
        confirm_with(&b, task, |stage, q| {
            let policy = metadata_sources::get(stage)?.background_art;
            assert!(!policy.cache_on_scrape);
            assert_eq!(policy.sources, vec!["kun"]);
            stage.database()?.save_metadata_cache(
                "kun",
                "showroom-art:test-task",
                Some("{}"),
                "success",
                None,
                &now(),
            )?;
            stage.database()?.apply_remote_fields(
                &q.game_id,
                "ymgal",
                "12",
                &[
                    ("title".into(), "Unexpected Changed Title".into()),
                    ("description".into(), "New Summary".into()),
                    ("publisher".into(), "Unexpected Changed Publisher".into()),
                ],
                &[],
                &now(),
                true,
            )
        })
        .unwrap();
        assert!(b
            .database()
            .unwrap()
            .metadata_cache_response("kun", "showroom-art:test-task")
            .unwrap()
            .is_some());
        let detail = b.database().unwrap().get_game(&game).unwrap();
        assert_eq!(detail.description.as_deref(), Some("New Summary"));
        assert_eq!(detail.summary.title, "Original Title");
        assert_eq!(
            detail.summary.publisher.as_deref(),
            Some("Original Publisher")
        );
        assert!(!detail
            .metadata
            .iter()
            .any(|f| f.provider == "ymgal" && f.field == "title"));
        assert_eq!(
            b.database().unwrap().metadata_field_orders(&game).unwrap()["description"],
            vec!["ymgal", "bangumi"]
        );
        assert_eq!(
            serde_json::to_value(metadata_sources::get(&b).unwrap()).unwrap(),
            global
        );
        drop(b);
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn missing_selected_data_restores_original_group_and_its_order() {
        let (root, b, game) = fixture();
        let before = b.database().unwrap().metadata_field_orders(&game).unwrap();
        let mut q = request(&game);
        q.field_orders
            .insert("description".into(), vec!["ymgal".into()]);
        let result = confirm_with(&b, q, |stage, q| {
            stage.database()?.apply_remote_fields(
                &q.game_id,
                "ymgal",
                "12",
                &[("title".into(), "Original Title".into())],
                &[],
                &now(),
                true,
            )
        })
        .unwrap();
        assert!(result.supplementation_message.unwrap().contains("保留原值"));
        assert_eq!(
            b.database()
                .unwrap()
                .get_game(&game)
                .unwrap()
                .description
                .as_deref(),
            Some("Original Summary")
        );
        assert_eq!(
            b.database().unwrap().metadata_field_orders(&game).unwrap()["description"],
            before["description"]
        );
        drop(b);
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn failed_and_locked_tasks_leave_original_records_intact() {
        let (root, b, game) = fixture();
        let before = serde_json::to_value(b.database().unwrap().get_game(&game).unwrap()).unwrap();
        assert!(confirm_with(&b, request(&game), |stage, q| {
            stage.database()?.apply_remote_fields(
                &q.game_id,
                "ymgal",
                "12",
                &[("description".into(), "Partial".into())],
                &[],
                &now(),
                true,
            )?;
            Err(invalid("fixture failure"))
        })
        .is_err());
        assert_eq!(
            serde_json::to_value(b.database().unwrap().get_game(&game).unwrap()).unwrap(),
            before
        );
        b.database()
            .unwrap()
            .put_setting(&format!("metadata.locked.{game}"), &true)
            .unwrap();
        assert!(confirm_with(&b, request(&game), |_, _| panic!(
            "locked tasks must not fetch"
        ))
        .is_err());
        drop(b);
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn explicit_task_sources_keep_store_name_while_overriding_other_selected_fields() {
        let (root, b, game) = fixture();
        std::fs::create_dir_all(root.join("covers")).unwrap();
        image::RgbImage::from_pixel(8, 12, image::Rgb([120, 90, 150]))
            .save(root.join("covers/store.png"))
            .unwrap();
        b.database()
            .unwrap()
            .apply_remote_fields(
                &game,
                "steam",
                "123",
                &[
                    ("title".into(), "Store Title".into()),
                    ("developer".into(), "Store Studio".into()),
                    ("cover_path".into(), "covers/store.png".into()),
                ],
                &[],
                "2020-01-01T00:00:00Z",
                true,
            )
            .unwrap();
        let mut q = request(&game);
        q.field_orders
            .insert("title_ja".into(), vec!["ymgal".into()]);
        q.field_orders.insert("cover".into(), vec!["ymgal".into()]);
        confirm_with(&b, q, |stage, q| {
            stage
                .database()?
                .set_metadata_field_orders(&q.game_id, &metadata_sources::get(stage)?.orders())?;
            let mut cover_scope = stage.clone();
            cover_scope.metadata_supplement = true;
            assert!(metadata_sources::needs_cover(
                &cover_scope,
                &q.game_id,
                "ymgal"
            )?);
            stage.database()?.apply_remote_fields(
                &q.game_id,
                "ymgal",
                "12",
                &[
                    ("title".into(), "Archive Title".into()),
                    ("description".into(), "New Summary".into()),
                    ("cover_path".into(), "covers/archive.png".into()),
                ],
                &[],
                &now(),
                true,
            )
        })
        .unwrap();
        let detail = b.database().unwrap().get_game(&game).unwrap();
        assert_eq!(detail.summary.title, "Store Title");
        assert_eq!(detail.summary.title_ja.as_deref(), Some("Archive Title"));
        assert_eq!(
            detail.summary.cover_url.as_deref(),
            Some("covers/archive.png")
        );
        assert_eq!(detail.summary.developer.as_deref(), Some("Store Studio"));
        assert!(detail
            .metadata
            .iter()
            .any(|f| f.provider == "steam" && f.field == "title"));
        drop(b);
        let _ = std::fs::remove_dir_all(root);
    }
}
