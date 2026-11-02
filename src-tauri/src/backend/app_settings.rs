//! Validated application preferences. Credentials have a separate native vault.
use super::*;
use serde::{Deserialize, Serialize};
pub const KEY: &str = "app.preferences";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TitleLanguage {
    #[default]
    Japanese,
    Chinese,
    English,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Typography {
    pub body_font_id: Option<String>,
    pub title_font_id: Option<String>,
    pub text_scale: u16,
    pub body_weight: u16,
    pub title_weight: u16,
}
impl Default for Typography {
    fn default() -> Self {
        Self {
            body_font_id: None,
            title_font_id: None,
            text_scale: 100,
            body_weight: 400,
            title_weight: 500,
        }
    }
}
impl Typography {
    pub fn validate(&self) -> Result<()> {
        if !(80..=150).contains(&self.text_scale)
            || !(100..=900).contains(&self.body_weight)
            || !(100..=900).contains(&self.title_weight)
            || [&self.body_font_id, &self.title_font_id]
                .iter()
                .any(|id| id.as_ref().is_some_and(|id| !super::fonts::valid_id(id)))
        {
            return Err(invalid("字体设置无效，请检查字号、字重和所选字体。"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomArtwork {
    pub path: String,
    pub aspect: f64,
}
impl CustomArtwork {
    fn valid(&self) -> bool {
        let hash = self
            .path
            .strip_prefix("covers/")
            .and_then(|path| path.strip_suffix(".png"));
        hash.is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()))
            && self.aspect.is_finite()
            && (0.1..=10.0).contains(&self.aspect)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtworkComposition {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
    pub fit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<CustomArtwork>,
}
impl Default for ArtworkComposition {
    fn default() -> Self {
        Self {
            x: 100.0,
            y: 50.0,
            zoom: 1.0,
            fit: "height".into(),
            image: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: String,
    pub palette: String,
    pub primary_title_language: TitleLanguage,
    pub secondary_title_language: Option<TitleLanguage>,
    pub glass_enabled: bool,
    pub startup_page: String,
    pub detail_layout: String,
    pub artwork_compositions: std::collections::BTreeMap<String, ArtworkComposition>,
    pub close_behavior: String,
    pub typography: Typography,
    pub gallery_columns: usize,
    pub bangumi_cover_source: String,
    pub vndb_cover_source: String,
    pub tag_limit: usize,
    pub launch_wait_seconds: u64,
    pub ui_refresh_seconds: u64,
    pub locale_emulator_path: String,
    pub magpie_path: String,
    pub default_locale_emulator: bool,
    pub default_magpie: bool,
    pub proxy_enabled: bool,
    pub proxy_mode: String,
    pub proxy_url: String,
    pub gallery_sort: std::collections::BTreeMap<String, String>,
    pub sidebar_game_order: std::collections::BTreeMap<String, Vec<String>>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "light".into(),
            palette: "wisteria".into(),
            primary_title_language: TitleLanguage::Japanese,
            secondary_title_language: Some(TitleLanguage::Chinese),
            glass_enabled: true,
            startup_page: "home".into(),
            detail_layout: "poster".into(),
            artwork_compositions: Default::default(),
            close_behavior: "ask".into(),
            typography: Typography::default(),
            gallery_columns: 5,
            bangumi_cover_source: "hikarinagi".into(),
            vndb_cover_source: "hikarinagi".into(),
            tag_limit: 10,
            launch_wait_seconds: 15,
            ui_refresh_seconds: 15,
            locale_emulator_path: String::new(),
            magpie_path: String::new(),
            default_locale_emulator: false,
            default_magpie: false,
            proxy_enabled: false,
            proxy_mode: "system".into(),
            proxy_url: String::new(),
            gallery_sort: Default::default(),
            sidebar_game_order: Default::default(),
        }
    }
}
impl Settings {
    pub fn validate(&self) -> Result<()> {
        self.typography.validate()?;
        if self.artwork_compositions.len() > 10000
            || self.artwork_compositions.iter().any(|(id, value)| {
                id.is_empty()
                    || id.len() > 200
                    || !value.x.is_finite()
                    || !value.y.is_finite()
                    || !value.zoom.is_finite()
                    || !(0.0..=100.0).contains(&value.x)
                    || !(0.0..=100.0).contains(&value.y)
                    || !(1.0..=2.0).contains(&value.zoom)
                    || !["height", "width", "contain", "cover", "stretch"]
                        .contains(&value.fit.as_str())
                    || value.image.as_ref().is_some_and(|image| !image.valid())
            })
        {
            return Err(invalid("背景构图设置无效。"));
        }
        if self.gallery_sort.len() > 1024
            || self.gallery_sort.iter().any(|(scope, mode)| {
                scope.is_empty()
                    || scope.len() > 200
                    || ![
                        "manual", "recent", "oldest", "title", "playtime", "played", "release",
                    ]
                    .contains(&mode.as_str())
            })
        {
            return Err(invalid("游戏库排序无效。"));
        }
        if self.sidebar_game_order.len() > 1024
            || self
                .sidebar_game_order
                .values()
                .map(Vec::len)
                .sum::<usize>()
                > 100_000
            || self.sidebar_game_order.iter().any(|(group, games)| {
                group.is_empty()
                    || group.len() > 200
                    || games.iter().any(|game| game.is_empty() || game.len() > 200)
                    || games.iter().collect::<std::collections::HashSet<_>>().len() != games.len()
            })
        {
            return Err(invalid("侧栏游戏排序无效。"));
        }
        if !["light", "dark"].contains(&self.theme.as_str())
            || ![
                "wisteria", "sea", "forest", "rose", "amber", "graphite", "black", "white", "jade",
                "coral",
            ]
            .contains(&self.palette.as_str())
            || !["home", "games", "immersive", "showroom"].contains(&self.startup_page.as_str())
            || !["poster", "cover"].contains(&self.detail_layout.as_str())
            || !["ask", "tray", "exit"].contains(&self.close_behavior.as_str())
            || !(3..=9).contains(&self.gallery_columns)
            || !["original", "hikarinagi"].contains(&self.bangumi_cover_source.as_str())
            || !["original", "hikarinagi"].contains(&self.vndb_cover_source.as_str())
            || !(1..=40).contains(&self.tag_limit)
            || !(1..=300).contains(&self.launch_wait_seconds)
            || !(1..=300).contains(&self.ui_refresh_seconds)
            || !["system", "manual"].contains(&self.proxy_mode.as_str())
        {
            return Err(invalid("设置值超出允许范围。"));
        }
        for path in [&self.locale_emulator_path, &self.magpie_path] {
            if !path.is_empty() && (!std::path::Path::new(path).is_absolute() || path.len() > 32768)
            {
                return Err(invalid("外部工具需要完整的文件路径。"));
            }
        }
        if !self.proxy_url.is_empty() || (self.proxy_enabled && self.proxy_mode == "manual") {
            let url =
                reqwest::Url::parse(&self.proxy_url).map_err(|_| invalid("代理地址无效。"))?;
            if !["http", "https", "socks5", "socks5h"].contains(&url.scheme())
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
                || url.path() != "/" && !url.path().is_empty()
            {
                return Err(invalid(
                    "代理只接受 HTTP、HTTPS 或 SOCKS5 主机和端口，不含账号。",
                ));
            }
        }
        Ok(())
    }
}
pub fn get(b: &Backend) -> Result<Settings> {
    if let Some(value) = &b.app_settings_snapshot {
        return Ok(value.clone());
    }
    let settings: Settings = b.database()?.setting(KEY)?.unwrap_or_default();
    settings.validate()?;
    Ok(settings)
}
pub fn save(b: &Backend, settings: Settings) -> Result<Settings> {
    let previous = get(b)?;
    settings.validate()?;
    if previous.typography != settings.typography {
        let fonts = super::fonts::list(b)?;
        for id in [
            &settings.typography.body_font_id,
            &settings.typography.title_font_id,
        ]
        .into_iter()
        .flatten()
        {
            if !fonts.iter().any(|font| &font.id == id)
                && previous.typography.body_font_id.as_ref() != Some(id)
                && previous.typography.title_font_id.as_ref() != Some(id)
            {
                return Err(invalid("所选字体已不存在，请重新选择。"));
            }
        }
    }
    let titles_changed = previous.primary_title_language != settings.primary_title_language;
    let mut database = b.database()?;
    crate::database::cloud_sync::record_preference_changes(&mut database, &previous, &settings)?;
    if titles_changed {
        database.project_titles(settings.primary_title_language)?;
    }
    drop(database);
    #[cfg(not(test))]
    super::network::configure(settings.clone());
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typography_defaults_are_compatible_and_limits_are_validated() {
        let settings: Settings =
            serde_json::from_str(r#"{"theme":"dark","typography":{"body_weight":600}}"#).unwrap();
        assert_eq!(settings.typography.text_scale, 100);
        assert_eq!(settings.typography.title_weight, 500);
        assert!(settings.typography.body_font_id.is_none());
        assert!(settings.validate().is_ok());
        for invalid in [
            Typography {
                text_scale: 79,
                ..Default::default()
            },
            Typography {
                text_scale: 151,
                ..Default::default()
            },
            Typography {
                text_scale: u16::MAX,
                ..Default::default()
            },
            Typography {
                body_weight: 0,
                ..Default::default()
            },
            Typography {
                body_weight: 99,
                ..Default::default()
            },
            Typography {
                body_weight: 901,
                ..Default::default()
            },
            Typography {
                body_weight: u16::MAX,
                ..Default::default()
            },
            Typography {
                title_font_id: Some("../private.ttf".into()),
                ..Default::default()
            },
        ] {
            assert!(invalid.validate().is_err());
        }
    }
    #[test]
    fn old_preferences_prompt_before_close_and_choices_persist() {
        let mut settings: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(settings.close_behavior, "ask");
        settings.close_behavior = "invalid".into();
        assert!(settings.validate().is_err());
        let root = std::env::temp_dir().join(id());
        let b = Backend::open(root.join("data")).unwrap();
        for behavior in ["tray", "exit", "ask"] {
            settings.close_behavior = behavior.into();
            save(&b, settings.clone()).unwrap();
            assert_eq!(get(&b).unwrap().close_behavior, behavior);
            assert_eq!(get(&b).unwrap().theme, "dark");
        }
        drop(b);
        let reopened = Backend::open(root.join("data")).unwrap();
        assert_eq!(get(&reopened).unwrap().close_behavior, "ask");
        drop(reopened);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn showroom_startup_page_survives_reopen() {
        let root = std::env::temp_dir().join(id());
        let backend = Backend::open(root.join("data")).unwrap();
        let mut settings = get(&backend).unwrap();
        settings.startup_page = "showroom".into();
        save(&backend, settings.clone()).unwrap();
        settings.startup_page = "unknown-page".into();
        assert!(save(&backend, settings).is_err());
        drop(backend);
        let reopened = Backend::open(root.join("data")).unwrap();
        assert_eq!(get(&reopened).unwrap().startup_page, "showroom");
        drop(reopened);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn detail_layout_preserves_legacy_default_and_survives_reopen() {
        let mut legacy: Settings =
            serde_json::from_str(r#"{"theme":"dark","startup_page":"games"}"#).unwrap();
        assert_eq!(legacy.detail_layout, "poster");
        let root = std::env::temp_dir().join(id());
        for layout in ["cover", "poster"] {
            let b = Backend::open(root.join("data")).unwrap();
            legacy.detail_layout = layout.into();
            save(&b, legacy.clone()).unwrap();
            drop(b);
            let b = Backend::open(root.join("data")).unwrap();
            let stored = get(&b).unwrap();
            assert_eq!(stored.detail_layout, layout);
            assert_eq!(stored.theme, "dark");
            assert_eq!(stored.startup_page, "games");
        }
        legacy.detail_layout = "unknown".into();
        assert!(legacy.validate().is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn artwork_fits_survive_reopen_and_legacy_settings_keep_height_fit() {
        let legacy: ArtworkComposition =
            serde_json::from_str(r#"{"x":25,"y":75,"zoom":1.3}"#).unwrap();
        assert_eq!(legacy.fit, "height");
        let root = std::env::temp_dir().join(id());
        let b = Backend::open(root.join("data")).unwrap();
        let mut settings = Settings::default();
        for fit in ["height", "width", "contain", "cover", "stretch"] {
            settings.artwork_compositions.insert(
                fit.into(),
                ArtworkComposition {
                    fit: fit.into(),
                    ..legacy.clone()
                },
            );
        }
        save(&b, settings.clone()).unwrap();
        drop(b);
        let b = Backend::open(root.join("data")).unwrap();
        let stored = get(&b).unwrap();
        for (id, composition) in &stored.artwork_compositions {
            assert_eq!(&composition.fit, id);
            assert_eq!(composition.x, 25.0);
        }
        settings.artwork_compositions.get_mut("height").unwrap().fit = "unsupported".into();
        assert!(settings.validate().is_err());
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn artwork_compositions_survive_reopen_and_reject_invalid_geometry() {
        let root = std::env::temp_dir().join(id());
        let b = Backend::open(root.join("data")).unwrap();
        let mut settings: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert!(settings.artwork_compositions.is_empty());
        settings.artwork_compositions.insert(
            "game-a".into(),
            ArtworkComposition {
                x: 0.0,
                y: 75.0,
                zoom: 1.4,
                ..Default::default()
            },
        );
        settings
            .artwork_compositions
            .insert("game-b".into(), ArtworkComposition::default());
        save(&b, settings.clone()).unwrap();
        drop(b);
        let b = Backend::open(root.join("data")).unwrap();
        let stored = get(&b).unwrap();
        assert_eq!(stored.artwork_compositions["game-a"].zoom, 1.4);
        assert_eq!(stored.artwork_compositions["game-a"].x, 0.0);
        assert_eq!(stored.artwork_compositions["game-b"].x, 100.0);
        assert_eq!(stored.theme, "dark");
        for invalid in [-1.0, 0.5, 2.1, f64::NAN, f64::INFINITY] {
            settings
                .artwork_compositions
                .get_mut("game-a")
                .unwrap()
                .zoom = invalid;
            assert!(settings.validate().is_err());
        }
        settings
            .artwork_compositions
            .get_mut("game-a")
            .unwrap()
            .zoom = 1.0;
        settings.artwork_compositions.get_mut("game-a").unwrap().x = 101.0;
        assert!(settings.validate().is_err());
        settings.artwork_compositions.remove("game-a");
        save(&b, settings).unwrap();
        assert!(!get(&b).unwrap().artwork_compositions.contains_key("game-a"));
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn custom_artwork_settings_only_accept_local_cache_receipts() {
        let mut settings = Settings::default();
        for path in [
            "/private/file.png",
            "covers/../file.png",
            "https://example.com/image.png",
            "covers/not-a-hash.png",
        ] {
            settings.artwork_compositions.insert(
                "a".into(),
                ArtworkComposition {
                    image: Some(CustomArtwork {
                        path: path.into(),
                        aspect: 1.7,
                    }),
                    ..Default::default()
                },
            );
            assert!(settings.validate().is_err());
        }
        let image = CustomArtwork {
            path: format!("covers/{}.png", "a".repeat(64)),
            aspect: 1.7,
        };
        settings.artwork_compositions.get_mut("a").unwrap().image = Some(image);
        assert!(settings.validate().is_ok());
        settings
            .artwork_compositions
            .get_mut("a")
            .unwrap()
            .image
            .as_mut()
            .unwrap()
            .aspect = f64::NAN;
        assert!(settings.validate().is_err());
    }
    #[test]
    fn immersive_startup_page_survives_reopen() {
        let root = std::env::temp_dir().join(id());
        let backend = Backend::open(root.join("data")).unwrap();
        let mut settings = get(&backend).unwrap();
        settings.startup_page = "immersive".into();
        save(&backend, settings).unwrap();
        drop(backend);
        let reopened = Backend::open(root.join("data")).unwrap();
        assert_eq!(get(&reopened).unwrap().startup_page, "immersive");
        drop(reopened);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn gallery_columns_default_bounds_and_persistence() {
        let legacy: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(legacy.gallery_columns, 5);
        let mut settings = legacy;
        for columns in 3..=9 {
            settings.gallery_columns = columns;
            assert!(settings.validate().is_ok());
        }
        for columns in [0, 2, 10, usize::MAX] {
            settings.gallery_columns = columns;
            assert!(settings.validate().is_err());
        }
        let root = std::env::temp_dir().join(id());
        let b = Backend::open(root.join("data")).unwrap();
        settings.gallery_columns = 9;
        save(&b, settings).unwrap();
        drop(b);
        let reopened = Backend::open(root.join("data")).unwrap();
        let saved = get(&reopened).unwrap();
        assert_eq!(saved.gallery_columns, 9);
        assert_eq!(saved.theme, "dark");
        drop(reopened);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn sidebar_order_defaults_and_persistence_preserve_other_preferences() {
        let legacy: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert!(legacy.sidebar_game_order.is_empty());
        assert!(legacy.gallery_sort.is_empty());
        let root = std::env::temp_dir().join(id());
        let b = Backend::open(root.join("data")).unwrap();
        let mut settings = legacy;
        settings
            .sidebar_game_order
            .insert("favorites".into(), vec!["game-b".into(), "game-a".into()]);
        settings
            .gallery_sort
            .insert("group:custom".into(), "manual".into());
        save(&b, settings).unwrap();
        drop(b);
        let reopened = Backend::open(root.join("data")).unwrap();
        let saved = get(&reopened).unwrap();
        assert_eq!(saved.gallery_sort["group:custom"], "manual");
        assert_eq!(saved.theme, "dark");
        assert_eq!(saved.sidebar_game_order["favorites"], ["game-b", "game-a"]);
        drop(reopened);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn sidebar_order_rejects_duplicate_and_empty_ids() {
        let mut settings = Settings::default();
        for games in [vec!["game-a".into(), "game-a".into()], vec![String::new()]] {
            settings
                .sidebar_game_order
                .insert("favorites".into(), games);
            assert!(settings.validate().is_err());
        }
    }
    #[test]
    fn gallery_sort_rejects_invalid_modes() {
        let mut settings = Settings::default();
        settings
            .gallery_sort
            .insert("group:a".into(), "unknown".into());
        assert!(settings.validate().is_err());
    }
    #[test]
    fn changing_primary_title_language_reprojects_existing_games() {
        let root = std::env::temp_dir().join(id());
        let b = Backend::open(root.join("data")).unwrap();
        let game = b
            .database()
            .unwrap()
            .import_installation(
                "/fixture/title-language",
                "本地文件夹",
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
                "kun",
                "517",
                &[
                    ("title_ja".into(), "アマカノ２＋".into()),
                    ("title_zh".into(), "甜蜜女友２＋".into()),
                    ("title_en".into(), "Amakano 2+".into()),
                ],
                &[],
                &now(),
                false,
            )
            .unwrap();
        assert_eq!(
            b.database().unwrap().get_game(&game).unwrap().summary.title,
            "アマカノ２＋"
        );
        let mut settings = get(&b).unwrap();
        settings.primary_title_language = TitleLanguage::Chinese;
        save(&b, settings.clone()).unwrap();
        assert_eq!(
            b.database().unwrap().get_game(&game).unwrap().summary.title,
            "甜蜜女友２＋"
        );
        settings.primary_title_language = TitleLanguage::English;
        save(&b, settings).unwrap();
        assert_eq!(
            b.database().unwrap().get_game(&game).unwrap().summary.title,
            "Amakano 2+"
        );
        drop(b);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn store_titles_survive_language_settings_scraping_updates_and_reopen() {
        use crate::domain::protocol::{GameStatus, InstallSource};
        let root = std::env::temp_dir().join(id());
        let b = Backend::open(root.join("data")).unwrap();
        let mut games = vec![];
        for (provider, name, source) in [
            (
                "hikarifield",
                "HIKARI FIELD 商店原名",
                InstallSource::Manual,
            ),
            ("steam", "Steam 商店原名", InstallSource::Steam),
        ] {
            let mut db = b.database().unwrap();
            let game = db
                .import_installation(
                    &format!("/fixture/{provider}"),
                    name,
                    None,
                    source,
                    &[],
                    "fixture",
                )
                .unwrap();
            if provider == "hikarifield" {
                let app = serde_json::from_value(
                    serde_json::json!({"id":7,"tag":"fixture","name":name,"have":1,"released":1}),
                )
                .unwrap();
                db.confirm_external_id(
                    &game,
                    "hikarifield",
                    crate::database::external_ids::ExternalEntity::StoreApp,
                    "7",
                    crate::database::external_ids::IdentityOrigin::Manual,
                    None,
                )
                .unwrap();
                db.import_hf_app(10, &app, None).unwrap();
            } else {
                db.apply_remote_fields(
                    &game,
                    provider,
                    "123",
                    &[("title".into(), name.into())],
                    &[],
                    &now(),
                    true,
                )
                .unwrap();
            }
            db.apply_remote_fields(
                &game,
                "kun",
                if provider == "hikarifield" {
                    "5171"
                } else if provider == "steam" {
                    "5172"
                } else {
                    "5173"
                },
                &[
                    ("title_ja".into(), "日本語の作品名".into()),
                    ("title_zh".into(), "中文作品名".into()),
                    ("title_en".into(), "English Title".into()),
                ],
                &[],
                &now(),
                false,
            )
            .unwrap();
            db.set_metadata_field_orders(
                &game,
                &["title_ja", "title_zh", "title_en"]
                    .into_iter()
                    .map(|field| (field.into(), vec!["kun".into()]))
                    .collect(),
            )
            .unwrap();
            db.put_setting(
                &format!("metadata.override_groups.{game}"),
                &vec!["title_ja", "title_zh", "title_en"],
            )
            .unwrap();
            assert_eq!(db.get_game(&game).unwrap().summary.title, name);
            games.push((game, name));
        }
        for language in [
            TitleLanguage::Japanese,
            TitleLanguage::Chinese,
            TitleLanguage::English,
        ] {
            let mut settings = get(&b).unwrap();
            settings.primary_title_language = language;
            save(&b, settings).unwrap();
            for (game, name) in &games {
                let mut db = b.database().unwrap();
                db.project_title(game, language).unwrap();
                let updated = db
                    .update_game(&crate::backend::types::UpdateGameRequest {
                        game_id: game.clone(),
                        title: (*name).into(),
                        status: GameStatus::NotStarted,
                        favorite: true,
                        hidden: false,
                        user_rating: Some(8.0),
                    })
                    .unwrap();
                assert_eq!(updated.summary.title, *name);
                assert!(updated.summary.favorite);
            }
        }
        drop(b);
        let reopened = Backend::open(root.join("data")).unwrap();
        for (game, name) in games {
            assert_eq!(
                reopened
                    .database()
                    .unwrap()
                    .get_game(&game)
                    .unwrap()
                    .summary
                    .title,
                name
            );
        }
        drop(reopened);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn reject_credential_urls_and_invalid_limits() {
        let mut s = Settings {
            proxy_enabled: true,
            proxy_mode: "manual".into(),
            proxy_url: "http://user:secret@localhost:8080".into(),
            ..Settings::default()
        };
        assert!(s.validate().is_err());
        s.proxy_url = "socks5h://127.0.0.1:1080".into();
        assert!(s.validate().is_ok());
        s.tag_limit = 41;
        assert!(s.validate().is_err());
    }
}
