use super::DomainState;
use crate::backend::{self, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BusinessSettingRow {
    pub key: String,
    pub value_json: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyMetadataRecordRow {
    pub id: String,
    pub game_id: String,
    pub provider: String,
    pub field_name: String,
    pub value_json: String,
    pub is_user_edited: bool,
    pub fetched_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LegacyDomainProjection {
    pub settings: Vec<BusinessSettingRow>,
    pub metadata_records: Vec<LegacyMetadataRecordRow>,
}

fn encode(value: &Value) -> Result<String> {
    serde_json::to_string(value).map_err(|_| backend::invalid("兼容数据无法序列化。"))
}

fn valid_string_array(value: &Value) -> bool {
    value.as_array().is_some_and(|items| {
        let mut seen = std::collections::HashSet::new();
        items.iter().all(|item| {
            item.as_str()
                .filter(|item| !item.trim().is_empty())
                .is_some_and(|item| seen.insert(item))
        })
    })
}

fn valid_field_orders(value: &Value) -> bool {
    value.as_object().is_some_and(|orders| {
        orders
            .iter()
            .all(|(field, order)| !field.trim().is_empty() && valid_string_array(order))
    })
}

fn optional_bool(value: &Value, message: &'static str) -> Result<Option<bool>> {
    if value.is_null() {
        Ok(None)
    } else {
        value
            .as_bool()
            .map(Some)
            .ok_or_else(|| backend::invalid(message))
    }
}

fn require_associated_row(changed: usize, message: &'static str) -> Result<()> {
    if changed == 0 {
        Err(backend::invalid(message))
    } else {
        Ok(())
    }
}

impl DomainState<'_> {
    /// Materializes settings keys expected by pre-0004 backup and sync readers.
    /// The returned rows are a projection; writing them back must use
    /// `import_legacy_domain_projection`.
    pub(crate) fn legacy_business_settings(&self) -> Result<Vec<BusinessSettingRow>> {
        let mut rows = Vec::new();
        let mut policies = self.connection.prepare(
            "SELECT game_id,is_locked,source_priority_json,field_orders_json,
                    override_groups_json,generated_title,updated_at
             FROM game_metadata_policies ORDER BY game_id",
        )?;
        let policies = policies.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, bool>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, bool>(5)?,
                row.get::<_, String>(6)?,
            ))
        })?;
        for row in policies {
            let (game, locked, priority, orders, groups, generated, updated_at) = row?;
            rows.push(BusinessSettingRow {
                key: format!("metadata.locked.{game}"),
                value_json: locked.to_string(),
                updated_at: updated_at.clone(),
            });
            rows.push(BusinessSettingRow {
                key: format!("metadata.priority.{game}"),
                value_json: priority,
                updated_at: updated_at.clone(),
            });
            rows.push(BusinessSettingRow {
                key: format!("metadata.field_orders.{game}"),
                value_json: orders,
                updated_at: updated_at.clone(),
            });
            rows.push(BusinessSettingRow {
                key: format!("metadata.override_groups.{game}"),
                value_json: groups,
                updated_at: updated_at.clone(),
            });
            rows.push(BusinessSettingRow {
                key: format!("metadata.generated_title.{game}"),
                value_json: generated.to_string(),
                updated_at,
            });
        }
        let mut installations = self.connection.prepare(
            "SELECT id,game_id,import_origin,idle_timeout_minutes,use_locale_emulator,
                    use_magpie,updated_at
             FROM game_installations ORDER BY id",
        )?;
        let installations = installations.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<u16>>(3)?,
                row.get::<_, Option<bool>>(4)?,
                row.get::<_, Option<bool>>(5)?,
                row.get::<_, String>(6)?,
            ))
        })?;
        for row in installations {
            let (id, _game, origin, idle, locale, magpie, updated_at) = row?;
            if origin != "local_scan" {
                rows.push(BusinessSettingRow {
                    key: format!("launch.origin.{id}"),
                    value_json: encode(&json!(origin))?,
                    updated_at: updated_at.clone(),
                });
            }
            rows.push(BusinessSettingRow {
                key: format!("launch.idle.{id}"),
                value_json: encode(&json!(idle))?,
                updated_at: updated_at.clone(),
            });
            rows.push(BusinessSettingRow {
                key: format!("launch.tools.{id}"),
                value_json: encode(&json!([locale, magpie]))?,
                updated_at,
            });
        }
        // The pre-0004 key has no device dimension, so its compatibility view
        // exposes this device's defaults only. Native backup/sync formats must
        // consume `game_default_installations` directly to preserve every
        // device's choice without emitting duplicate settings keys.
        let current_device =
            super::super::installation_versions::current_device_id(self.connection)?;
        let mut defaults = self.connection.prepare(
            "SELECT game_id,installation_id,updated_at
             FROM game_default_installations
             WHERE device_id=?1
             ORDER BY game_id",
        )?;
        let defaults = defaults.query_map([&current_device], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in defaults {
            let (game, installation, updated_at) = row?;
            rows.push(BusinessSettingRow {
                key: format!("launch.preferred.{game}"),
                value_json: encode(&json!(installation))?,
                updated_at,
            });
        }
        let mut corrections = self.connection.prepare(
            "SELECT session_id,sequence,previous_seconds,duration_seconds,reason,corrected_at
             FROM play_session_corrections ORDER BY session_id,sequence",
        )?;
        let corrections = corrections.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, u32>(1)?,
                super::super::library::unsigned(row, 2)?,
                super::super::library::unsigned(row, 3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
            ))
        })?;
        let mut correction_values: std::collections::BTreeMap<String, (Vec<Value>, String)> =
            std::collections::BTreeMap::new();
        for row in corrections {
            let (session, _sequence, previous, duration, reason, corrected_at) = row?;
            let entry = correction_values
                .entry(session)
                .or_insert_with(|| (Vec::new(), corrected_at.clone()));
            entry.0.push(json!({
                "previous_seconds": previous,
                "duration_seconds": duration,
                "reason": reason,
                "corrected_at": corrected_at,
            }));
            entry.1 = corrected_at;
        }
        for (session, (values, updated_at)) in correction_values {
            rows.push(BusinessSettingRow {
                key: format!("playtime.corrections.{session}"),
                value_json: encode(&Value::Array(values))?,
                updated_at,
            });
        }
        let mut checkpoints = self.connection.prepare(
            "SELECT session_id,occurred_at,duration_seconds,updated_at
             FROM play_session_runtime ORDER BY session_id",
        )?;
        let checkpoints = checkpoints.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                super::super::library::unsigned(row, 2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        for row in checkpoints {
            let (session, occurred_at, duration_seconds, updated_at) = row?;
            rows.push(BusinessSettingRow {
                key: format!("playtime.checkpoint.{session}"),
                value_json: encode(&json!({
                    "occurred_at": occurred_at,
                    "duration_seconds": duration_seconds,
                }))?,
                updated_at,
            });
        }
        rows.sort_by(|left, right| left.key.cmp(&right.key));
        Ok(rows)
    }

    /// Imports old settings and manual metadata. Call after old installations,
    /// sessions and games have been restored so every foreign key can resolve.
    pub(crate) fn import_legacy_domain_projection(
        &mut self,
        projection: &LegacyDomainProjection,
    ) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        apply_legacy_domain_projection(&tx, projection)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn import_legacy_domain_projection_with_connection(
        connection: &Connection,
        projection: &LegacyDomainProjection,
    ) -> Result<()> {
        apply_legacy_domain_projection(connection, projection)
    }
}

fn apply_legacy_domain_projection(
    connection: &Connection,
    projection: &LegacyDomainProjection,
) -> Result<()> {
    for row in &projection.metadata_records {
        if row.provider != "manual" || !row.is_user_edited {
            continue;
        }
        let value: Value = serde_json::from_str(&row.value_json)
            .map_err(|_| backend::invalid("旧资料记录中的值无效。"))?;
        let value = if value.as_str().is_some_and(str::is_empty) {
            Value::Null
        } else if row.field_name == "source_rating" {
            if value.is_null() {
                Value::Null
            } else {
                let rating = value
                    .as_str()
                    .and_then(|value| {
                        serde_json::from_str::<Value>(&format!("[{value}]"))
                            .ok()
                            .and_then(|value| value.get(0).and_then(Value::as_f64))
                    })
                    .filter(|rating| rating.is_finite() && (0.0..=10.0).contains(rating))
                    .ok_or_else(|| backend::invalid("旧来源评分无效。"))?;
                json!(rating)
            }
        } else {
            if !value.is_null() && !value.is_string() {
                return Err(backend::invalid("旧资料记录中的值类型无效。"));
            }
            value
        };
        connection.execute(
            "INSERT INTO metadata_overrides(game_id,field_name,value_json,updated_at)
                 VALUES(?1,?2,?3,?4)
                 ON CONFLICT(game_id,field_name) DO UPDATE SET
                     value_json=excluded.value_json,
                     updated_at=excluded.updated_at",
            params![row.game_id, row.field_name, encode(&value)?, row.fetched_at],
        )?;
    }
    for row in &projection.settings {
        let value: Value = serde_json::from_str(&row.value_json)
            .map_err(|_| backend::invalid("旧设置中的 JSON 无效。"))?;
        if let Some(game) = row.key.strip_prefix("metadata.locked.") {
            let locked = value
                .as_bool()
                .ok_or_else(|| backend::invalid("旧资料锁定设置无效。"))?;
            let changed = connection.execute(
                "UPDATE game_metadata_policies SET is_locked=?1,updated_at=?2 WHERE game_id=?3",
                params![locked, row.updated_at, game],
            )?;
            require_associated_row(changed, "旧资料锁定设置引用了不存在的作品。")?;
        } else if let Some(game) = row.key.strip_prefix("metadata.priority.") {
            if !valid_string_array(&value) {
                return Err(backend::invalid("旧来源顺序设置无效。"));
            }
            let changed = connection.execute(
                    "UPDATE game_metadata_policies SET source_priority_json=?1,updated_at=?2 WHERE game_id=?3",
                    params![row.value_json, row.updated_at, game],
                )?;
            require_associated_row(changed, "旧来源顺序设置引用了不存在的作品。")?;
        } else if let Some(game) = row.key.strip_prefix("metadata.field_orders.") {
            if !valid_field_orders(&value) {
                return Err(backend::invalid("旧字段顺序设置无效。"));
            }
            let changed = connection.execute(
                    "UPDATE game_metadata_policies SET field_orders_json=?1,updated_at=?2 WHERE game_id=?3",
                    params![row.value_json, row.updated_at, game],
                )?;
            require_associated_row(changed, "旧字段顺序设置引用了不存在的作品。")?;
        } else if let Some(game) = row.key.strip_prefix("metadata.override_groups.") {
            if !valid_string_array(&value) {
                return Err(backend::invalid("旧资料覆盖组设置无效。"));
            }
            let changed = connection.execute(
                    "UPDATE game_metadata_policies SET override_groups_json=?1,updated_at=?2 WHERE game_id=?3",
                    params![row.value_json, row.updated_at, game],
                )?;
            require_associated_row(changed, "旧资料覆盖组设置引用了不存在的作品。")?;
        } else if let Some(game) = row.key.strip_prefix("metadata.generated_title.") {
            let generated = value
                .as_bool()
                .ok_or_else(|| backend::invalid("旧生成标题设置无效。"))?;
            let changed = connection.execute(
                    "UPDATE game_metadata_policies SET generated_title=?1,updated_at=?2 WHERE game_id=?3",
                    params![generated, row.updated_at, game],
                )?;
            require_associated_row(changed, "旧生成标题设置引用了不存在的作品。")?;
        } else if let Some(install) = row.key.strip_prefix("launch.origin.") {
            let origin = value
                .as_str()
                .filter(|origin| {
                    matches!(
                        *origin,
                        "local_scan" | "manual" | "steam" | "hikarifield" | "imported" | "unknown"
                    )
                })
                .ok_or_else(|| backend::invalid("旧安装来源设置无效。"))?;
            if connection.execute(
                "UPDATE game_installations SET import_origin=?1,updated_at=?2 WHERE id=?3",
                params![origin, row.updated_at, install],
            )? == 0
            {
                return Err(backend::invalid("旧安装来源引用了不存在的安装。"));
            }
        } else if let Some(install) = row.key.strip_prefix("launch.idle.") {
            let idle = if value.is_null() {
                None
            } else {
                Some(
                    value
                        .as_u64()
                        .filter(|minutes| (1..=120).contains(minutes))
                        .and_then(|minutes| i64::try_from(minutes).ok())
                        .ok_or_else(|| backend::invalid("旧空闲暂停设置无效。"))?,
                )
            };
            if connection.execute(
                "UPDATE game_installations SET idle_timeout_minutes=?1,updated_at=?2 WHERE id=?3",
                params![idle, row.updated_at, install],
            )? == 0
            {
                return Err(backend::invalid("旧空闲暂停设置引用了不存在的安装。"));
            }
        } else if let Some(install) = row.key.strip_prefix("launch.tools.") {
            let values = value
                .as_array()
                .filter(|values| values.len() == 2)
                .ok_or_else(|| backend::invalid("旧启动工具设置无效。"))?;
            let locale = optional_bool(&values[0], "旧区域模拟设置无效。")?;
            let magpie = optional_bool(&values[1], "旧 Magpie 设置无效。")?;
            if connection.execute(
                "UPDATE game_installations
                     SET use_locale_emulator=?1,use_magpie=?2,updated_at=?3 WHERE id=?4",
                params![locale, magpie, row.updated_at, install],
            )? == 0
            {
                return Err(backend::invalid("旧启动工具设置引用了不存在的安装。"));
            }
        } else if let Some(game) = row.key.strip_prefix("launch.preferred.") {
            let install = value
                .as_str()
                .ok_or_else(|| backend::invalid("旧默认安装设置无效。"))?;
            let device: Option<String> = connection
                .query_row(
                    "SELECT device_id FROM game_installations WHERE id=?1 AND game_id=?2",
                    params![install, game],
                    |row| row.get(0),
                )
                .optional()?;
            let device =
                device.ok_or_else(|| backend::invalid("旧默认安装引用了不匹配的安装或作品。"))?;
            connection.execute(
                "INSERT INTO game_default_installations(
                        game_id,device_id,installation_id,updated_at
                     ) VALUES(?1,?2,?3,?4)
                     ON CONFLICT(game_id,device_id) DO UPDATE SET
                         installation_id=excluded.installation_id,
                         updated_at=excluded.updated_at",
                params![game, device, install, row.updated_at],
            )?;
        } else if let Some(session) = row.key.strip_prefix("playtime.corrections.") {
            let values = value
                .as_array()
                .ok_or_else(|| backend::invalid("旧游玩修正记录无效。"))?;
            connection.execute(
                "DELETE FROM play_session_corrections WHERE session_id=?1",
                [session],
            )?;
            for (index, correction) in values.iter().enumerate() {
                let sequence = index as u32 + 1;
                let previous_seconds = correction["previous_seconds"]
                    .as_u64()
                    .and_then(|seconds| i64::try_from(seconds).ok())
                    .ok_or_else(|| backend::invalid("旧游玩修正中的原时长无效。"))?;
                let duration_seconds = correction["duration_seconds"]
                    .as_u64()
                    .and_then(|seconds| i64::try_from(seconds).ok())
                    .filter(|seconds| *seconds <= crate::backend::playtime::MAX_DURATION as i64)
                    .ok_or_else(|| backend::invalid("旧游玩修正中的新时长无效。"))?;
                let reason = correction["reason"]
                    .as_str()
                    .filter(|reason| {
                        !reason.trim().is_empty()
                            && reason.chars().count() <= 500
                            && !reason.chars().any(char::is_control)
                    })
                    .ok_or_else(|| backend::invalid("旧游玩修正原因无效。"))?;
                let corrected_at = correction["corrected_at"]
                    .as_str()
                    .filter(|time| chrono::DateTime::parse_from_rfc3339(time).is_ok())
                    .ok_or_else(|| backend::invalid("旧游玩修正时间无效。"))?;
                connection.execute(
                        "INSERT INTO play_session_corrections(
                            id,session_id,sequence,previous_seconds,duration_seconds,reason,corrected_at
                         ) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                        params![
                            format!("{session}:import:{sequence}"),
                            session,
                            sequence,
                            previous_seconds,
                            duration_seconds,
                            reason,
                            corrected_at,
                        ],
                    )?;
            }
        } else if let Some(session) = row.key.strip_prefix("playtime.checkpoint.") {
            let occurred_at = value["occurred_at"]
                .as_str()
                .filter(|time| chrono::DateTime::parse_from_rfc3339(time).is_ok())
                .ok_or_else(|| backend::invalid("旧游玩检查点时间无效。"))?;
            let duration_seconds = value["duration_seconds"]
                .as_u64()
                .and_then(|seconds| i64::try_from(seconds).ok())
                .filter(|seconds| *seconds <= crate::backend::playtime::MAX_DURATION as i64)
                .ok_or_else(|| backend::invalid("旧游玩检查点时长无效。"))?;
            connection.execute(
                "INSERT INTO play_session_runtime(
                        session_id,occurred_at,duration_seconds,updated_at
                     ) VALUES(?1,?2,?3,?4)
                     ON CONFLICT(session_id) DO UPDATE SET
                         occurred_at=excluded.occurred_at,
                         duration_seconds=excluded.duration_seconds,
                         updated_at=excluded.updated_at",
                params![session, occurred_at, duration_seconds, row.updated_at],
            )?;
        }
    }
    Ok(())
}
