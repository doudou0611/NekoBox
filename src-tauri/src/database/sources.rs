use super::{
    external_ids::{
        confirm_with_connection, entity_type_for_provider, retain_only_external_id_with_connection,
        ExternalEntity, IdentityOrigin,
    },
    Database,
};
use crate::{
    backend::{self, types::BindSourceRequest, Result},
    domain::models::ExternalSource,
};
use rusqlite::params;

fn push_unique(items: &mut Vec<ExternalSource>, source: ExternalSource) {
    if !items.iter().any(|item| item.url == source.url) {
        items.push(source);
    }
}

impl Database {
    pub fn bind_external_source(
        &mut self,
        request: &BindSourceRequest,
    ) -> Result<Vec<ExternalSource>> {
        self.get_game(&request.game_id)?;
        self.ensure_metadata_unlocked(&request.game_id)?;
        let provider = request.provider.trim().to_ascii_lowercase();
        let steam_install = if provider == "steam" {
            let install_id = request
                .install_id
                .as_ref()
                .ok_or_else(|| backend::invalid("请选择要绑定的安装版本。"))?;
            let install = self.installation(install_id)?;
            if install.game_id != request.game_id {
                return Err(backend::invalid("安装版本不属于该作品。"));
            }
            Some((install_id.clone(), install))
        } else {
            None
        };
        let transaction = self.connection.transaction()?;
        match provider.as_str() {
            "steam" => {
                let (id, _) = steam_install
                    .as_ref()
                    .ok_or_else(|| backend::invalid("请选择要绑定的安装版本。"))?;
                let value = request.value.trim();
                let app_id = if value.is_empty() {
                    None
                } else {
                    Some(
                        value
                            .parse::<i64>()
                            .map_err(|_| backend::invalid("Steam AppID 必须是正整数。"))?,
                    )
                };
                if app_id.is_some_and(|id| id <= 0) {
                    return Err(backend::invalid("Steam AppID 必须是正整数。"));
                }
                if let Some(app_id) = app_id {
                    transaction.execute(
                        "UPDATE game_installations
                         SET steam_app_id=?1,updated_at=?2
                         WHERE id=?3",
                        params![app_id, backend::now(), id],
                    )?;
                    // The identity row is game-scoped. Clear stale per-install
                    // projections so an old AppID cannot outlive an explicit rebind.
                    transaction.execute(
                        "UPDATE game_installations
                         SET steam_app_id=NULL
                         WHERE game_id=?1 AND id<>?2 AND steam_app_id IS NOT NULL",
                        params![request.game_id, id],
                    )?;
                } else {
                    // An explicit unbind applies to the game-level source and
                    // must clear every installation projection, not only the
                    // installation selected in the request.
                    transaction.execute(
                        "UPDATE game_installations
                         SET steam_app_id=NULL
                         WHERE game_id=?1 AND steam_app_id IS NOT NULL",
                        [&request.game_id],
                    )?;
                }
                let external_id = app_id.map(|id| id.to_string());
                retain_only_external_id_with_connection(
                    &transaction,
                    &request.game_id,
                    "steam",
                    ExternalEntity::StoreApp,
                    external_id.as_deref(),
                )?;
                if let Some(external_id) = external_id {
                    confirm_with_connection(
                        &transaction,
                        &request.game_id,
                        "steam",
                        ExternalEntity::StoreApp,
                        &external_id,
                        IdentityOrigin::Manual,
                        Some(&format!(
                            "https://store.steampowered.com/app/{external_id}/"
                        )),
                    )?;
                }
            }
            "dlsite" => {
                let value = request.value.trim();
                let remote_id =
                    if value.is_empty() {
                        None
                    } else {
                        Some(dlsite_product_id(value).ok_or_else(|| {
                            backend::invalid("请粘贴 DLsite 官方商品 HTTPS 地址。")
                        })?)
                    };
                retain_only_external_id_with_connection(
                    &transaction,
                    &request.game_id,
                    "dlsite",
                    ExternalEntity::Release,
                    remote_id.as_deref(),
                )?;
                if let Some(remote_id) = remote_id.as_deref() {
                    confirm_with_connection(
                        &transaction,
                        &request.game_id,
                        "dlsite",
                        ExternalEntity::Release,
                        remote_id,
                        IdentityOrigin::Manual,
                        Some(value),
                    )?;
                    // Keep legacy metadata as a read/export projection, while the
                    // identity table remains the source of truth for bindings.
                    transaction.execute(
                        "UPDATE metadata_records
                         SET remote_id=?1,source_url=?2
                         WHERE game_id=?3 AND provider='dlsite'",
                        params![remote_id, value, request.game_id],
                    )?;
                    transaction.execute("INSERT INTO metadata_records(id,game_id,provider,remote_id,field_name,value_json,source_url,is_user_edited) VALUES(?1,?2,'dlsite',?3,'official_product',?4,?5,1) ON CONFLICT(game_id,provider,field_name) DO UPDATE SET remote_id=excluded.remote_id,value_json=excluded.value_json,source_url=excluded.source_url,is_user_edited=1",params![backend::id(),request.game_id,remote_id,serde_json::to_string(value).map_err(|_| backend::invalid("链接无效。"))?,value])?;
                } else {
                    transaction.execute("DELETE FROM metadata_records WHERE game_id=? AND provider='dlsite' AND field_name='official_product'", [&request.game_id])?;
                    // Cached field values may remain useful, but a restored
                    // snapshot must not derive a new live source from them.
                    transaction.execute(
                        "UPDATE metadata_records
                         SET remote_id=NULL,source_url=NULL
                         WHERE game_id=? AND provider='dlsite'",
                        [&request.game_id],
                    )?;
                }
            }
            _ => return Err(backend::invalid("仅支持 Steam 和 DLsite 人工来源绑定。")),
        }
        transaction.commit()?;
        self.list_external_sources(&request.game_id)
    }

    pub fn list_external_sources(&self, game_id: &str) -> Result<Vec<ExternalSource>> {
        self.get_game(game_id)?;
        let mut items = Vec::new();
        let mut identities = self.connection.prepare(
            "SELECT provider,entity_type,external_id,source_url
             FROM game_external_ids
             WHERE game_id=?1 AND binding_status='confirmed'
             ORDER BY provider,entity_type,external_id",
        )?;
        for row in identities.query_map([game_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })? {
            let (provider, entity_type, remote_id, source_url) = row?;
            if entity_type != entity_type_for_provider(&provider).as_str() {
                continue;
            }
            if let Some(source) = external_source(&provider, &remote_id, source_url.as_deref()) {
                push_unique(&mut items, source);
            }
        }
        Ok(items)
    }
}

fn external_source(
    provider: &str,
    remote_id: &str,
    source_url: Option<&str>,
) -> Option<ExternalSource> {
    let id = remote_id.trim();
    let positive_numeric = || {
        id.parse::<u64>()
            .ok()
            .filter(|value| *value > 0)
            .map(|_| ())
    };
    let (kind, label, url) = match provider {
        "steam" => {
            positive_numeric()?;
            (
                "steam",
                "Steam 官方商店",
                format!("https://store.steampowered.com/app/{id}/"),
            )
        }
        "kun" => {
            if id.len() > 20
                || !id.bytes().all(|byte| byte.is_ascii_digit())
                || !id.bytes().any(|byte| byte != b'0')
            {
                return None;
            }
            (
                "kun",
                "鲲 Galgame 作品页",
                format!("https://www.kungal.com/galgame/{id}"),
            )
        }
        "ymgal" => {
            positive_numeric()?;
            (
                "ymgal",
                "月幕 Galgame 作品页",
                format!("https://www.ymgal.games/ga{id}"),
            )
        }
        "vndb" => {
            let number = id.strip_prefix('v')?;
            if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            ("vndb", "VNDB 作品页", format!("https://vndb.org/{id}"))
        }
        "bangumi" => {
            if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            (
                "bangumi",
                "Bangumi 作品页",
                format!("https://bgm.tv/subject/{id}"),
            )
        }
        "hikarinagi" => {
            if id.len() > 20
                || !id.bytes().all(|byte| byte.is_ascii_digit())
                || !id.bytes().any(|byte| byte != b'0')
            {
                return None;
            }
            (
                "hikarinagi",
                "Hikarinagi 作品页",
                format!("https://www.hikarinagi.org/galgames/{id}"),
            )
        }
        "dlsite" => {
            let url = source_url?;
            if dlsite_product_id(url).as_deref() != Some(id) {
                return None;
            }
            ("dlsite", "DLsite 官方商品", url.to_owned())
        }
        _ => return None,
    };
    Some(ExternalSource {
        kind: kind.into(),
        label: label.into(),
        provider: provider.into(),
        url,
        remote_id: Some(id.into()),
        official: true,
    })
}

fn dlsite_product_id(value: &str) -> Option<String> {
    let url = reqwest::Url::parse(value).ok()?;
    let host = url.host_str()?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || !(host == "dlsite.com" || host.ends_with(".dlsite.com"))
    {
        return None;
    }
    let id = url
        .path()
        .split("/product_id/")
        .nth(1)?
        .strip_suffix(".html")?;
    let digits = id
        .strip_prefix("RJ")
        .or_else(|| id.strip_prefix("VJ"))
        .or_else(|| id.strip_prefix("BJ"))?;
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        backend,
        database::external_ids::{ExternalEntity, IdentityResolution},
        domain::protocol::InstallSource,
    };

    #[test]
    fn dlsite_urls_reject_credentials_redirect_hosts_and_non_products() {
        for invalid in [
            "http://www.dlsite.com/maniax/work/=/product_id/RJ123.html",
            "https://user@www.dlsite.com/maniax/work/=/product_id/RJ123.html",
            "https://dlsite.com.evil.test/maniax/work/=/product_id/RJ123.html",
            "https://www.dlsite.com/",
            "https://www.dlsite.com/maniax/work/=/product_id/RJ.html",
        ] {
            assert!(dlsite_product_id(invalid).is_none());
        }
        assert_eq!(
            dlsite_product_id("https://www.dlsite.com/maniax/work/=/product_id/RJ123.html")
                .as_deref(),
            Some("RJ123")
        );
    }
    #[test]
    fn binding_validates_ownership_and_preserves_launch_configuration() {
        let mut db = Database::in_memory().unwrap();
        let game = db
            .import_installation(
                "/fixture/source",
                "作品",
                None,
                InstallSource::Manual,
                &[],
                "sources",
            )
            .unwrap();
        let install = db.get_game(&game).unwrap().summary.installations[0]
            .id
            .clone();
        let mut request = BindSourceRequest {
            game_id: game.clone(),
            install_id: Some(install.clone()),
            provider: "steam".into(),
            value: "123".into(),
        };
        assert_eq!(
            db.bind_external_source(&request).unwrap()[0]
                .remote_id
                .as_deref(),
            Some("123")
        );
        assert!(db.installation(&install).unwrap().executable_path.is_none());
        db.connection
            .execute(
                "INSERT INTO game_installations(
                    id,game_id,absolute_path,folder_name,steam_app_id
                 ) VALUES('second',?, '/fixture/second','second',789)",
                [&game],
            )
            .unwrap();
        request.value = "-1".into();
        assert!(db.bind_external_source(&request).is_err());
        assert_eq!(
            db.installation(&install).unwrap().steam_app_id.as_deref(),
            Some("123")
        );
        request.value = "456".into();
        assert_eq!(
            db.bind_external_source(&request).unwrap()[0]
                .remote_id
                .as_deref(),
            Some("456")
        );
        assert_eq!(
            db.installation(&install).unwrap().steam_app_id.as_deref(),
            Some("456")
        );
        let second_app_id: Option<i64> = db
            .connection
            .query_row(
                "SELECT steam_app_id FROM game_installations WHERE id='second'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(second_app_id.is_none());
        request.value.clear();
        assert!(db.bind_external_source(&request).unwrap().is_empty());
        assert!(db.installation(&install).unwrap().steam_app_id.is_none());
        assert_eq!(
            db.resolve_external_id("steam", ExternalEntity::StoreApp, "123")
                .unwrap(),
            IdentityResolution::Unbound
        );
        assert_eq!(
            db.resolve_external_id("steam", ExternalEntity::StoreApp, "456")
                .unwrap(),
            IdentityResolution::Unbound
        );
        request.provider = "dlsite".into();
        request.value = "https://www.dlsite.com/maniax/work/=/product_id/RJ123.html".into();
        assert_eq!(db.bind_external_source(&request).unwrap()[0].kind, "dlsite");
        assert_eq!(
            db.resolve_external_id("dlsite", ExternalEntity::Release, "RJ123")
                .unwrap(),
            IdentityResolution::Confirmed(game.clone())
        );
        request.value = "https://www.dlsite.com/maniax/work/=/product_id/RJ456.html".into();
        assert_eq!(
            db.bind_external_source(&request).unwrap()[0]
                .remote_id
                .as_deref(),
            Some("RJ456")
        );
        assert_eq!(
            db.resolve_external_id("dlsite", ExternalEntity::Release, "RJ123")
                .unwrap(),
            IdentityResolution::Unbound
        );
        let projected_id: String = db
            .connection
            .query_row(
                "SELECT remote_id FROM metadata_records
                 WHERE game_id=? AND provider='dlsite' AND field_name='official_product'",
                [&game],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(projected_id, "RJ456");
        request.value.clear();
        assert!(db.bind_external_source(&request).unwrap().is_empty());
        assert_eq!(
            db.resolve_external_id("dlsite", ExternalEntity::Release, "RJ456")
                .unwrap(),
            IdentityResolution::Unbound
        );
        let live_remote_ids: i64 = db
            .connection
            .query_row(
                "SELECT count(*) FROM metadata_records
                 WHERE game_id=? AND provider='dlsite' AND remote_id IS NOT NULL",
                [&game],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(live_remote_ids, 0);
    }
    #[test]
    fn derives_only_official_sources() {
        let mut db = Database::in_memory().unwrap();
        let root = std::env::temp_dir().join(format!("gm-sources-{}", backend::id()));
        std::fs::create_dir_all(&root).unwrap();
        let game = db
            .import_installation(
                root.to_str().unwrap(),
                "作品",
                None,
                InstallSource::Steam,
                &[],
                "sources",
            )
            .unwrap();
        let install = db.get_game(&game).unwrap().summary.installations[0]
            .id
            .clone();
        db.connection
            .execute(
                "UPDATE game_installations SET steam_app_id=12345 WHERE id=?",
                [&install],
            )
            .unwrap();
        db.connection.execute("INSERT INTO metadata_records(id,game_id,provider,remote_id,field_name,value_json,source_url) VALUES('v',?,'vndb','v123','title','\"作品\"','https://vndb.org/v123')", [&game]).unwrap();
        db.connection.execute("INSERT INTO metadata_records(id,game_id,provider,remote_id,field_name,value_json,source_url) VALUES('b',?,'bangumi','123','cover_url','\"封面\"','https://bgm.tv/subject/123')", [&game]).unwrap();
        db.connection.execute("INSERT INTO metadata_records(id,game_id,provider,remote_id,field_name,value_json,source_url) VALUES('d',?,'dlsite','RJ0001','title','\"商品\"','https://example.invalid/RJ0001')", [&game]).unwrap();
        db.backfill_legacy_external_links().unwrap();
        // The identity rows remain authoritative even if compatibility fields
        // are cleared by an old consumer.
        db.connection
            .execute(
                "UPDATE game_installations SET steam_app_id=NULL WHERE id=?",
                [&install],
            )
            .unwrap();
        db.connection
            .execute("DELETE FROM metadata_records WHERE game_id=?", [&game])
            .unwrap();
        let items = db.list_external_sources(&game).unwrap();
        assert_eq!(items.len(), 3);
        assert!(items.iter().any(|item| item.kind == "steam"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
