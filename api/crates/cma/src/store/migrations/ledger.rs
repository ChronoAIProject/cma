//! Service inputs for the shared durable migration ledger.
use cma_kit_mongo::migrations::{self, MigrationStep};
use mongodb::{Client, ClientSession, Database};
use std::{ops::Deref, time::Duration};

use super::{steps::Step, Result};
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};

pub(super) const COLLECTION: &str = "agent_manager_migrations";

pub(super) use migrations::Lease;
pub(super) type Identity = migrations::Identity<Step>;

pub(super) struct Ledger(migrations::Ledger<Step>);

impl Ledger {
    #[cfg(test)]
    pub(super) fn new(client: Client, database: Database) -> Self {
        Self::for_step(client, database, Step::Activity)
    }

    pub(super) fn for_step(client: Client, database: Database, step: Step) -> Self {
        Self(migrations::Ledger::for_step(client, database, step))
    }
}

impl Deref for Ledger {
    type Target = migrations::Ledger<Step>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl MigrationStep for Step {
    const COLLECTION: &'static str = self::COLLECTION;
    const STEPS: &'static [Self] = &Step::ALL;
    const IO: Duration = super::IO;

    fn id(self) -> &'static str {
        self.id()
    }

    fn checksum(self) -> String {
        self.checksum()
    }

    fn max_changes(self) -> i64 {
        self.max_changes()
    }

    fn effect_field(self) -> &'static str {
        self.effect_field()
    }

    fn validate_identity(source: &str, image: &str) -> Result<()> {
        let hash = |value: &str, length| {
            value.len() == length
                && value
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        };
        if !hash(source, 40)
            || !image
                .split_once("@sha256:")
                .is_some_and(|(repository, digest)| {
                    (repository.ends_with("/cma-agent-manager") || repository.ends_with("/cma-api"))
                        && hash(digest, 64)
                })
        {
            return Err("apply requires a release build SHA and immutable API image reference");
        }
        Ok(())
    }

    async fn start_transaction(session: &mut ClientSession) -> mongodb::error::Result<()> {
        start_transaction(session).await
    }

    async fn commit_transaction(session: &mut ClientSession) -> CommitOutcome {
        commit_transaction(session).await
    }
}
