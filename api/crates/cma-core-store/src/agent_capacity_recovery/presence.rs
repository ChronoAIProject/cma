//! Optional scheduling presence; this hint never grants recovery authority.
use layer2_core::sandbox::agent_capacity_recovery::ports::RecoveryError;
use mongodb::bson::doc;
use std::time::Duration;

use super::observations::{Observation, Phase};
use super::COLLECTION;
use crate::CoreStore;

pub mod rules;

impl CoreStore {
    /// Whether the recovery work collection is installed in this database.
    // formal: core — Report the installed collection only by its exact name. | library type | List the names within two seconds and borrow each one. | agent_capacity_recovery::presence::rules::collection_listed
    pub async fn capacity_recovery_work_exists(&self) -> Result<bool, RecoveryError> {
        let mut observed = Observation::new(Phase::Presence);
        let agents = self.agents();
        let database = agents.client().database(&agents.namespace().db);
        let names = tokio::time::timeout(Duration::from_secs(2), async {
            database
                .list_collection_names()
                .filter(doc! {"name": COLLECTION})
                .await
        })
        .await
        .map_err(|_| observed.deadline())?
        .map_err(|error| observed.driver(&error))?;
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let present = rules::collection_listed(&names, COLLECTION);
        if present {
            observed.complete();
        } else {
            observed.absent();
        }
        Ok(present)
    }
}
