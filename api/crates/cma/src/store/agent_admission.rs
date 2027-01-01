//! Atomic Mongo admission for an agent and its owned worktree.

use std::future::Future;

use cma_core_store::agent_admission::commit::{admit_agent, AdmissionOptions, AdmissionSteps};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{
    AgentAdmission, AgentAdmissionResult, AgentAdmissionStore, SandboxStoreError,
};
use layer2_core::trigger_domain::LaunchInitiation;
use mongodb::bson::doc;

#[cfg(test)]
use super::agent_admission_records::reconcile_created;
use super::agent_admission_records::{AdmissionReceipt, EVIDENCE};
use super::sandbox_mongo::{wait_for_reconciliation, MongoSandboxStore};

pub(in crate::store) use cma_core_store::agent_admission::{
    classify_agent_insert, command_ids_at, input_evidence, ADMISSION_INPUT,
};
pub(in crate::store) use cma_core_store::agent_admission_errors::helper_error;
pub(in crate::store) use cma_core_store::agent_admission_integrity as initial_integrity;

pub(in crate::store) mod attribution;
#[cfg(test)]
pub(in crate::store) mod startup_fixtures;
pub(in crate::store) mod trigger_protocol;

use super::agent_log_segments::{
    admission::apply_catalogue, source_keys::CmaReadPort, transaction_scope::TransactionScope,
};

#[cfg(test)]
use super::agent_log_segments::admission::apply as apply_admission;

pub(in crate::store) use cma_core_store::agent_admission_errors::ApplyError;

#[path = "agent_admission/error_port.rs"]
mod errors;

/// The steps of an admission that still belong to this package.
pub(in crate::store) static ADMISSION: AdmissionSteps<MongoSandboxStore, CmaReadPort> =
    AdmissionSteps {
        evidence: &EVIDENCE,
        logs: MongoSandboxStore::logs,
        apply: apply_in_scope,
        wait: |_, context, read| Box::pin(wait_for_reconciliation(context, read)),
        agent_admitted: MongoSandboxStore::notify_agent_admitted,
        command_admitted: MongoSandboxStore::notify_agent_command_admitted_for_sandbox,
    };

fn apply_in_scope<'a>(
    store: &'a MongoSandboxStore,
    admission: &'a AgentAdmission,
    options: &'a AdmissionOptions,
    scope: &'a mut TransactionScope<'_>,
) -> BoxFuture<'a, Result<AdmissionReceipt, ApplyError>> {
    Box::pin(apply_catalogue(
        store,
        admission,
        options.reuse_existing,
        options.catalogue,
        options.initiation.as_ref(),
        options.lifecycle_token.as_deref(),
        scope,
    ))
}

impl MongoSandboxStore {
    fn admit_agent_with_reuse(
        &self,
        admission: AgentAdmission,
        reuse_existing: bool,
        catalogue: bool,
        initiation: Option<LaunchInitiation>,
    ) -> impl Future<Output = Result<AgentAdmissionResult, SandboxStoreError>> + '_ {
        let options = AdmissionOptions {
            reuse_existing,
            catalogue,
            initiation,
            lifecycle_token: None,
        };
        Box::pin(admit_agent(self, &ADMISSION, admission, options))
    }

    fn admit_claimed_agent(
        &self,
        admission: AgentAdmission,
        token: String,
    ) -> impl Future<Output = Result<AgentAdmissionResult, SandboxStoreError>> + '_ {
        let options = AdmissionOptions {
            reuse_existing: false,
            catalogue: true,
            initiation: None,
            lifecycle_token: Some(token),
        };
        Box::pin(admit_agent(self, &ADMISSION, admission, options))
    }
}

#[cfg(test)]
#[path = "agent_admission_mongo_integration_tests.rs"]
pub(in crate::store) mod mongo_integration_tests;
