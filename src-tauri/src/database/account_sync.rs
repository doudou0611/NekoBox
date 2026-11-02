use super::Database;
use crate::{backend::Result, domain::models::GameDetail};
impl Database {
    pub fn account_sync_game_count(&self) -> Result<usize> {
        Ok(self
            .connection
            .query_row("SELECT count(*) FROM games", [], |row| row.get::<_, i64>(0))?
            as usize)
    }
    pub fn account_sync_games(&self, provider: &str) -> Result<Vec<(GameDetail, String)>> {
        let mut stmt=self.connection.prepare("SELECT game_id,min(external_id) FROM game_external_ids WHERE provider=?1 AND entity_type='work' AND binding_status='confirmed' GROUP BY game_id HAVING count(*)=1 ORDER BY game_id")?;
        let ids = stmt
            .query_map([provider], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        ids.into_iter()
            .map(|(id, remote)| self.get_game(&id).map(|game| (game, remote)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_requires_a_single_confirmed_work_identity() {
        for provider in ["bangumi", "hikarinagi"] {
            let db = Database::in_memory().unwrap();
            db.connection
                .execute("INSERT INTO games(id,title) VALUES('g','Game')", [])
                .unwrap();
            db.connection.execute(
                "INSERT INTO metadata_records(id,game_id,provider,remote_id,field_name,value_json)
                 VALUES('evidence','g',?1,'42','title','\"Old evidence\"')", [provider]).unwrap();
            assert!(db.account_sync_games(provider).unwrap().is_empty());
            db.connection.execute(
                "INSERT INTO game_external_ids(id,game_id,provider,entity_type,external_id,binding_status,origin)
                 VALUES('identity','g',?1,'work','77','conflict','manual')", [provider]).unwrap();
            assert!(db.account_sync_games(provider).unwrap().is_empty());
            db.connection
                .execute(
                    "UPDATE game_external_ids SET binding_status='confirmed'",
                    [],
                )
                .unwrap();
            assert_eq!(db.account_sync_games(provider).unwrap()[0].1, "77");
            db.connection
                .execute("DELETE FROM metadata_records", [])
                .unwrap();
            assert_eq!(db.account_sync_games(provider).unwrap()[0].1, "77");
            db.connection.execute(
                "INSERT INTO game_external_ids(id,game_id,provider,entity_type,external_id,binding_status,origin)
                 VALUES('second','g',?1,'work','88','confirmed','manual')", [provider]).unwrap();
            assert!(db.account_sync_games(provider).unwrap().is_empty());
            db.connection
                .execute("DELETE FROM game_external_ids WHERE id='second'", [])
                .unwrap();
            db.connection
                .execute("UPDATE game_external_ids SET entity_type='release'", [])
                .unwrap();
            assert!(db.account_sync_games(provider).unwrap().is_empty());
        }
    }
}
