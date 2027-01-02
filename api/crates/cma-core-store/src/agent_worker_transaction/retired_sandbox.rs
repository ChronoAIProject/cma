//! Hold the retiring Sandbox that proves the absent runtime of a Stop or a final Delete.
use cma_kit_mongo::signed;
use layer2_core::sandbox::{
    lifecycle::MajorOpKind,
    store::{
        missing_runtime_stop_is_eligible, retiring_sandbox_process_is_absent,
        validate_agent_work_mutation_with_sandbox, AgentWorkMutation, SandboxStoreError,
    },
    Agent, Sandbox, Worktree,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::{
    contention::{diagnose_phase, diagnose_validation},
    publication_step::{numbered_publication, publishes_stop},
    skill_result::{refused, rules::stored_parent},
};
use crate::{
    agent_admission_errors::ApplyError, work_schema::envelope, worktrees::rules::cas_matched_one,
    CoreStore, DOCUMENT_SCHEMA_VERSION,
};

pub mod rules;
use rules::{final_delete, needs_sandbox, refuses_missing_runtime, AbsentRuntime};

/// How the application reads a Sandbox, and whether it accepts the Stop of a missing runtime.
#[derive(Clone, Copy)]
pub struct RetiredSandbox {
    pub read: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    pub missing_runtime_stop: bool,
}

/// Report a publication that ends its Agent without a receipt of the runtime.
// formal: core — Name the Stop or the final Delete that needs its Sandbox as proof. | Layer 2 Agent and mutation | Compare the numbered step, both statuses and the receipts. Also decided by agent_worker_transaction::retired_sandbox::rules::final_delete. | agent_worker_transaction::retired_sandbox::rules::needs_sandbox
pub fn ends_without_receipt(current: &Agent, mutation: &AgentWorkMutation) -> bool {
    let next = &mutation.agent;
    let numbered = numbered_publication(current, mutation, MajorOpKind::DeleteAgent);
    let deletes = final_delete(numbered, current.status, next.status);
    let same_receipts = next.work.receipts == current.work.receipts;
    needs_sandbox(publishes_stop(current, mutation), deletes, same_receipts)
}

/// The write serializes the proof with every concurrent publication of the same Sandbox.
// formal: core — Judge the publication with its Sandbox, then hold that Sandbox at the revision that was read. | MongoDB driver and Layer 2 validation | Refuse a missing runtime before the validation, and write only after it. Also decided by agent_worker_transaction::retired_sandbox::rules::refuses_missing_runtime, agent_worker_transaction::skill_result::rules::stored_parent. | worktrees::rules::cas_matched_one
pub async fn fence_retired_sandbox(
    store: &CoreStore,
    sandboxes: RetiredSandbox,
    (current, tree, entry_count): (&Agent, &Worktree, u64),
    mutation: &AgentWorkMutation,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let rows = store.sandboxes();
    let row = rows
        .find_one(doc! {"_id": current.sandbox_id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    let row = stored_parent(row).map_err(refused)?;
    let sandbox = (sandboxes.read)(&row).map_err(ApplyError::Domain)?;
    let stop = AbsentRuntime {
        stops: publishes_stop(current, mutation),
        process_absent: retiring_sandbox_process_is_absent(current, &sandbox),
        runtime_missing: missing_runtime_stop_is_eligible(current, &sandbox),
        accepted: sandboxes.missing_runtime_stop,
    };
    if refuses_missing_runtime(&stop) {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    validate_agent_work_mutation_with_sandbox(current, tree, entry_count, mutation, &sandbox)
        .map_err(|error| {
            diagnose_validation(current, mutation, &error);
            ApplyError::Domain(error)
        })?;
    let held = rows
        .update_one(
            unchanged(&sandbox)?,
            doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}},
        )
        .session(session)
        .await
        .map_err(|error| {
            diagnose_phase(mutation, "retired_sandbox_fence", &error);
            ApplyError::Driver(error)
        })?;
    if cas_matched_one(held.matched_count) {
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

// formal: blocked — Select the Sandbox at the revision that was read. | BSON document builder and Kit integer conversion | A revision above Int64 is a conflict. | retired_sandbox::a_proved_absence_holds_the_sandbox_that_was_read
fn unchanged(sandbox: &Sandbox) -> Result<Document, ApplyError> {
    let revision = signed(sandbox.revision, "retiring sandbox revision")
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    Ok(envelope::query(doc! {
        "_id": sandbox.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": revision,
    }))
}
