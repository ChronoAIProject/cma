//! Read back the exact rows issued by Sandbox launch repair.

use layer2_core::sandbox::{SandboxCredentialSource, SandboxStoreError};
use mongodb::{bson::Document, ClientSession};
use std::future::Future;

pub mod rules;

use rules::{
    launch_repair_guard_pending, launch_repair_guard_route, launch_repair_missing_field,
    launch_repair_parent_matches, GuardRoute,
};

pub const LAUNCH_WORKSPACE_PIN: &str = "op_create_workspace";
pub const LAUNCH_WORKSPACE_LINEAGE: &str = "op_create_workspace_lineage";
pub const LAUNCH_ADDITIONAL_WORKSPACES: &str = "op_create_additional_workspaces";

pub const CLEARED_FIELDS: [&str; 4] = [
    "op_retry_at_ms",
    "op_rollback_cause",
    "op_committed_phase",
    "op_terminal_result",
];

const ISSUED_FIELDS: [&str; 9] = [
    "op_lease",
    "shard_id",
    "owner_epoch",
    "runtime_generation",
    "op_quiescence_target",
    "op_attempt",
    LAUNCH_WORKSPACE_PIN,
    LAUNCH_WORKSPACE_LINEAGE,
    LAUNCH_ADDITIONAL_WORKSPACES,
];

pub enum GuardRead {
    Stored(Document),
    Refused,
    Driver(mongodb::error::Error),
}

pub struct LaunchRepairReceipt<G> {
    fields: Document,
    guard: Option<G>,
}

impl<G> LaunchRepairReceipt<G> {
    // formal: core — Capture issued BSON values in order or report the first missing field. | sandbox_transactions::launch_repair_receipt::rules::launch_repair_missing_field
    pub fn capture(fields: &Document) -> Result<Self, SandboxStoreError> {
        let observed = ISSUED_FIELDS.map(|field| fields.get(field));
        if let Some(index) = launch_repair_missing_field(&observed) {
            return Err(SandboxStoreError::Corrupt(format!(
                "Launch repair did not issue {}",
                ISSUED_FIELDS[index]
            )));
        }
        let issued = ISSUED_FIELDS
            .into_iter()
            .zip(observed)
            .filter_map(|(field, value)| value.map(|value| (field.to_owned(), value.clone())))
            .collect();
        Ok(Self {
            fields: issued,
            guard: None,
        })
    }

    // formal: no decision — Attach the original optional guard after the existing write.
    pub fn with_guard(mut self, guard: Option<G>) -> Self {
        self.guard = guard;
        self
    }

    // formal: core — Observe exact BSON types and values for issued fields and presence of the cleared fields. | sandbox_transactions::launch_repair_receipt::rules::launch_repair_parent_matches
    fn matches_parent(&self, row: &Document) -> bool {
        // Mongo query equality can also match an element in a BSON array.
        let issued = ISSUED_FIELDS.map(|field| match self.fields.get(field) {
            Some(value) => row.get(field) == Some(value),
            None => false,
        });
        let cleared = CLEARED_FIELDS.map(|field| !row.contains_key(field));
        launch_repair_parent_matches(issued, cleared)
    }

    // formal: core — Qualify the read on the caller's same snapshot. | BSON Document and the supplied guard read | A missing or different parent refuses before the guard is read. | sandbox_transactions::launch_repair_receipt::rules::launch_repair_parent_matches
    pub async fn matches<'a, F>(
        &'a self,
        session: &'a mut ClientSession,
        row: Option<&Document>,
        credential: &SandboxCredentialSource,
        read_guard: impl FnOnce(&'a mut ClientSession, &'a G) -> F,
    ) -> Result<bool, SandboxStoreError>
    where
        F: Future<Output = GuardRead> + Send,
    {
        let Some(row) = row else {
            return Ok(false);
        };
        if !self.matches_parent(row) {
            return Ok(false);
        }
        self.guard_matches(session, credential, read_guard).await
    }

    // formal: core — Accept a provided credential, refuse a missing guard and read a retained one. | MongoDB ClientSession and the supplied guard read | The read uses the caller's session once. | sandbox_transactions::launch_repair_receipt::rules::launch_repair_guard_route
    async fn guard_matches<'a, F>(
        &'a self,
        session: &'a mut ClientSession,
        credential: &SandboxCredentialSource,
        read_guard: impl FnOnce(&'a mut ClientSession, &'a G) -> F,
    ) -> Result<bool, SandboxStoreError>
    where
        F: Future<Output = GuardRead> + Send,
    {
        match launch_repair_guard_route(credential.is_managed(), self.guard.as_ref()) {
            GuardRoute::Provided => Ok(true),
            GuardRoute::Refused => Ok(false),
            GuardRoute::Read(guard) => stored_guard_is_pending(read_guard(session, guard).await),
        }
    }
}

// formal: core — Accept only a stored guard that is still pending. | BSON Document and driver error | A refused read is no match, and a driver error stays unavailable. | sandbox_transactions::launch_repair_receipt::rules::launch_repair_guard_pending
fn stored_guard_is_pending(read: GuardRead) -> Result<bool, SandboxStoreError> {
    match read {
        GuardRead::Stored(row) => Ok(launch_repair_guard_pending(row.get_str("status").ok())),
        GuardRead::Driver(error) => Err(SandboxStoreError::Unavailable(error.to_string())),
        GuardRead::Refused => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::{doc, Bson};

    fn issued_fields() -> Document {
        doc! {
            "op_lease": {"op_id": "fixture-repair"},
            "shard_id": 5_i32,
            "owner_epoch": 7_i64,
            "runtime_generation": 3_i64,
            "op_quiescence_target": {"kind": "allocation"},
            "op_attempt": 0_i64,
            LAUNCH_WORKSPACE_PIN: {"id": "fixture-default"},
            LAUNCH_WORKSPACE_LINEAGE: {"op_id": "fixture-create", "originating_fence": 1_i64},
            LAUNCH_ADDITIONAL_WORKSPACES: [{"id": "fixture-extra"}],
        }
    }

    #[test]
    fn readback_requires_every_issued_value_and_cleared_field() {
        let exact = issued_fields();
        let receipt = LaunchRepairReceipt::<()>::capture(&exact).unwrap();
        assert!(receipt.matches_parent(&exact));
        for (field, expected) in &exact {
            let mut changed = exact.clone();
            changed.remove(field);
            assert!(!receipt.matches_parent(&changed), "missing {field}");
            assert!(LaunchRepairReceipt::<()>::capture(&changed).is_err());
            changed.insert(field, Bson::Array(vec![expected.clone()]));
            assert!(!receipt.matches_parent(&changed), "wrapped {field}");
            let other = match expected {
                Bson::Int32(value) => Bson::Int32(value + 1),
                Bson::Int64(value) => Bson::Int64(value + 1),
                Bson::Document(_) => Bson::Document(doc! {"different": true}),
                Bson::Array(_) => Bson::Array(Vec::new()),
                _ => panic!("unexpected receipt fixture type"),
            };
            changed.insert(field, other);
            assert!(!receipt.matches_parent(&changed), "wrong {field}");
        }
        for field in CLEARED_FIELDS {
            let mut changed = exact.clone();
            changed.insert(field, Bson::Null);
            assert!(!receipt.matches_parent(&changed), "retained {field}");
        }
    }
}
