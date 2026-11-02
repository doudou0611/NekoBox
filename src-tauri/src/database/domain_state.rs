//! Shared domain primitives used by the production database facades.
//!
//! Player state, metadata policy and installation CRUD already live on the
//! public `Database` API. This module holds the path semantics, play-session
//! transaction helpers and legacy settings adapters those facades delegate to.

mod compatibility;
mod install;
mod playtime;

use super::Database;
use rusqlite::Connection;

pub(crate) use compatibility::{BusinessSettingRow, LegacyDomainProjection};
pub(crate) use install::{normalize_installation_path, path_semantics_for_path, PathSemantics};
pub(crate) use playtime::{
    PlaySessionCorrectionRequest, PlaySessionOrigin, RuntimeCheckpoint, SessionCreation,
};

pub(crate) struct DomainState<'a> {
    connection: &'a Connection,
}

impl Database {
    pub(crate) fn domain_state(&self) -> DomainState<'_> {
        DomainState {
            connection: &self.connection,
        }
    }
}

#[cfg(test)]
mod tests;
