//! The readbacks of the core store with the evidence of this store, as the tests ask for them.
use cma_core_store::agent_admission::{commit, records};
use layer2_core::sandbox::store::{
    AgentAdmission, AgentAdmissionResult, AgentCreation, SandboxStoreError,
};
use mongodb::bson::Timestamp;

use super::{CreatedReceipt, ReusedReceipt, EVIDENCE};
use crate::store::{agent_admission::ADMISSION, sandbox_mongo::MongoSandboxStore};

type Answer = Result<AgentAdmissionResult, SandboxStoreError>;

pub(in crate::store) async fn replay_after_duplicate(
    store: &MongoSandboxStore,
    admission: &AgentAdmission,
    snapshot_time: Timestamp,
) -> Result<Option<AgentAdmissionResult>, SandboxStoreError> {
    records::replay_after_duplicate(store.logs(), &EVIDENCE.replay, admission, snapshot_time).await
}

pub(in crate::store) async fn reconcile_created(
    store: &MongoSandboxStore,
    receipt: &CreatedReceipt,
    snapshot_time: impl Into<Option<Timestamp>>,
) -> Result<bool, SandboxStoreError> {
    records::reconcile_created(store.logs(), &EVIDENCE, receipt, snapshot_time).await
}

pub(in crate::store) async fn reconcile_existing(
    store: &MongoSandboxStore,
    admission: &AgentAdmission,
    expected: AgentCreation,
    at: Option<Timestamp>,
) -> Answer {
    commit::reconcile_existing(store, &ADMISSION, admission, expected, at).await
}

pub(in crate::store) async fn reconcile_reused(
    store: &MongoSandboxStore,
    admission: &AgentAdmission,
    receipt: Box<ReusedReceipt>,
    at: Option<Timestamp>,
) -> Answer {
    commit::reconcile_reused(store, &ADMISSION, admission, receipt, at).await
}
