//! Guarded observations and dispatch markers for a cold create.

pub mod cold_allocation;
#[doc(hidden)]
pub mod cold_allocation_rules;
#[doc(hidden)]
pub mod rules;
pub mod save;

use self::rules::{
    agent_is_unpublished, prepared_workspace_is_own, publication_time, published_profile,
    rollback_window, settled_work, undispatched_step, CreateWork, PreparedLease, PublishedProfile,
    StartingAgent, UndispatchedStep,
};
use crate::create_rollback::cold_receiver::ALLOCATION_DISPATCH;
use crate::create_rollback::create_allocation_dispatch::{
    cold_allocation_dispatch, journaled_cold_allocation_dispatch,
};
use crate::create_rollback::home_dispatch::{
    unbound_original, HOME_ACK, HOME_DISPATCH, HOME_SINGLE_SEND_ORIGIN,
};
use crate::create_rollback::home_dispatch_rules::home_send_window;
use crate::create_rollback::matches_prepared_agent;
use crate::create_rollback::terminal_receipt::DETACHED_AUTHORITY;
use crate::create_rollback::V2_CLAIM_GUARD;
use crate::guarded::{transition_with_fence_where, GuardedWriteError, TransitionOutcome};
use crate::work_schema::numbered_phase::operation_phase_filter;
use crate::CoreStore;
use cma_kit_mongo::signed;
use cma_operation_runner::fenced_timeout::OperationContext;
use cma_sandbox_domain::OpExecPhase;
use layer2_core::profiles::{content_digest, AgentProfileSnapshot};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox, SandboxWorkState};
use mongodb::bson::{self, doc, Document};
use mongodb::options::ReadConcern;

/// Stored time at which a finished Create published its result.
pub const CREATE_PUBLICATION_AT: &str = "op_create_publication_at";

impl CoreStore {
    /// A fenced unbound Home prevents compute dispatch. After the original
    /// deadline its sole PVC request may still be outstanding and needs a debt.
    // formal: blocked — Read the held row of a Create in rollback, then the pool claims of an unbound Home. | MongoDB driver and BSON | Decided by create_progress::rules::rollback_window, create_progress::rules::undispatched_step and create_progress::cold_allocation_rules::claim_is_absent. | create_progress::an_unanswered_read_confirms_nothing
    pub async fn confirm_undispatched_create_rollback(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        let plain = cold_allocation_dispatch(ctx)?;
        let window = rollback_window(ctx.lease.phase).ok_or(SandboxStoreError::Conflict)?;
        let row = self
            .sandboxes()
            .find_one(undispatched_rollback(ctx, plain, window)?)
            .projection(doc! {ALLOCATION_DISPATCH:1, HOME_DISPATCH:1, HOME_SINGLE_SEND_ORIGIN:1, HOME_ACK:1, "owner":1, "record.lifecycle.home":1})
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?;
        let has_marker = row
            .as_ref()
            .map(|row| row.contains_key(ALLOCATION_DISPATCH));
        let row = row.unwrap_or_default();
        match undispatched_step(has_marker, || {
            unbound_original(&row, ctx).map(|original| original.is_some())
        })? {
            UndispatchedStep::Refuse => Ok(false),
            UndispatchedStep::Confirm => Ok(true),
            UndispatchedStep::ReadClaims => {
                let owner = row
                    .get_str("owner")
                    .map_err(|_| SandboxStoreError::Conflict)?;
                self.pool_claim_is_absent(ctx, owner).await
            }
        }
    }

    /// A single majority-acknowledged CAS records possible provider dispatch.
    // formal: blocked — Record the plain dispatch marker. | MongoDB driver | No choice here. record_cold_dispatch decides. | create_progress::only_an_executing_create_records_its_dispatch
    pub async fn begin_cold_create_allocation(
        &self,
        ctx: &OperationContext,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        self.record_cold_dispatch(ctx, cold_allocation_dispatch(ctx)?)
            .await
    }

    /// Start the first dispatch with the one-send provider protocol.
    /// Older executing writers require the exact unversioned marker.
    // formal: blocked — Record the dispatch marker of the one-send protocol. | MongoDB driver | No choice here. record_cold_dispatch decides. | create_progress::only_an_executing_create_records_its_dispatch
    pub async fn begin_journaled_cold_create_allocation(
        &self,
        ctx: &OperationContext,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        self.record_cold_dispatch(ctx, journaled_cold_allocation_dispatch(ctx)?)
            .await
    }

    // formal: blocked — Write the marker once, before the deadline and without a runtime. | MongoDB driver and BSON | Decided by create_rollback::home_dispatch_rules::home_send_window. | create_progress::only_an_executing_create_records_its_dispatch
    async fn record_cold_dispatch(
        &self,
        ctx: &OperationContext,
        intent: Document,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let window =
            home_send_window(ctx.lease.phase).ok_or(SandboxStoreError::InvalidTransaction(
                "create allocation dispatch requires an executing lease",
            ))?;
        let envelope = open_dispatch(ctx, &intent, window)?;
        let mut session = self
            .sandboxes()
            .client()
            .start_session()
            .await
            .map_err(unavailable)?;
        transition_with_fence_where(
            &self.sandboxes(),
            &mut session,
            ctx.sandbox_id.as_str(),
            ctx.lease.op_fence,
            "provisioning",
            envelope,
            doc! {"$set": {ALLOCATION_DISPATCH: intent}},
        )
        .await
        .map_err(refused_write)
    }

    /// Recover the actual timestamp of the committed result so B1 can compare
    /// the same mutation and companion receipt when the caller retries.
    // formal: blocked — Read the time of the committed result of this operation. | MongoDB driver and BSON | Decided by create_progress::rules::publication_time. | create_progress::an_unanswered_read_confirms_nothing
    pub async fn create_publication_at(
        &self,
        ctx: &OperationContext,
        proposed: &str,
    ) -> Result<String, SandboxStoreError> {
        let row = self
            .sandboxes()
            .find_one(committed_publication(ctx)?)
            .projection(doc! {CREATE_PUBLICATION_AT: 1})
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?;
        let stored = row.as_ref().map(|row| row.get_str(CREATE_PUBLICATION_AT));
        publication_time(stored, proposed)
            .map(str::to_owned)
            .map_err(corrupt)
    }
}

/// The held row of a Create in rollback whose compute was never dispatched.
// formal: blocked — Name the row without a runtime, a guard and an open Home request. | BSON | Decided by create_progress::rules::rollback_window. The caller passes its comparison. | create_progress::an_unanswered_send_counts_from_the_deadline
pub fn undispatched_rollback(
    ctx: &OperationContext,
    plain: Document,
    window: &str,
) -> Result<Document, SandboxStoreError> {
    let authority =
        operation_phase_filter("provisioning", ctx, OpExecPhase::FencingRollback, true)?;
    let origin = signed(ctx.lease.originating_fence(), "originating_fence")
        .map_err(SandboxStoreError::Corrupt)?;
    let dispatch = format!("${ALLOCATION_DISPATCH}");
    Ok(doc! {"$and": [
        authority,
        {"$expr": {"$and": [
            {"$eq": [
                {"$ifNull": ["$op_lease.admitted_fence", "$op_lease.op_fence"]},
                origin,
            ]},
            {"$or": [
                {"$and": [
                    {"$eq": [{"$type": &dispatch}, "missing"]},
                    {"$in": [{"$type": "$record.lifecycle.home"}, ["missing", "null"]]},
                ]},
                {"$and": [
                    {"$eq": [dispatch, {"$literal": plain}]},
                    {"$or":[
                        {"$eq": [{"$type": format!("${HOME_ACK}")}, "object"]},
                        {window: [{"$toLong":"$$NOW"}, "$op_lease.deadline_at_ms"]},
                    ]},
                    {"$eq": [{"$type": "$op_create_provider_posts"}, "missing"]},
                ]},
            ]},
            {"$eq": [{"$type": format!("${V2_CLAIM_GUARD}")}, "missing"]},
            {"$eq": [{"$type": format!("${DETACHED_AUTHORITY}")}, "missing"]},
            {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]},
        ]}},
    ]})
}

/// The held row that has no dispatch or exactly this one.
// formal: blocked — Name the row without a runtime, before its deadline, with no marker or the same one. | BSON | Decided by create_rollback::home_dispatch_rules::home_send_window. The caller passes its comparison. | create_progress::a_dispatch_is_recorded_once
pub fn open_dispatch(
    ctx: &OperationContext,
    intent: &Document,
    window: &str,
) -> Result<Document, SandboxStoreError> {
    let marker = format!("${ALLOCATION_DISPATCH}");
    let authority = operation_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)?;
    Ok(doc! {
        "$and": [
            authority,
            {"$expr": {"$and": [
                {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]},
                {window: [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
                {"$or": [
                    {"$eq": [{"$type": &marker}, "missing"]},
                    {"$eq": [&marker, {"$literal": intent}]},
                ]},
            ]}},
        ],
    })
}

/// The row whose terminal belongs to this operation.
// formal: blocked — Name the operation, its current fence and the fence of its result. | BSON | No choice here. | create_progress::a_retry_keeps_the_committed_time
pub fn committed_publication(ctx: &OperationContext) -> Result<Document, SandboxStoreError> {
    let fence = signed(ctx.lease.op_fence, "op_fence").map_err(SandboxStoreError::Corrupt)?;
    Ok(doc! {
        "_id": ctx.sandbox_id.as_str(),
        "op_lease.op_id": &ctx.lease.op_id,
        "op_lease.op_fence": fence,
        "op_terminal_result.op_fence": fence,
    })
}

/// End the scheduling of a Create that published its result.
// formal: core — Move the scheduling state through the rule and store its result. | Layer 2 Sandbox aggregate | Every field of the state goes through the rule. | create_progress::rules::settled_work
pub fn settle_create_work(sandbox: &mut Sandbox, at: &str) {
    let work = &mut sandbox.work;
    let settled = settled_work(
        CreateWork {
            authority_protocol: work.authority_protocol.take(),
            execution: work.execution.take(),
            prepared_installation_digest: work.prepared_installation_digest.take(),
            retirement_credential_recovery: work.retirement_credential_recovery.take(),
            ready_at: std::mem::take(&mut work.ready_at),
            next_fence: work.next_fence,
            attempts: work.attempts,
            lease: work.lease.take(),
        },
        at.to_owned(),
    );
    *work = SandboxWorkState {
        authority_protocol: settled.authority_protocol,
        execution: settled.execution,
        prepared_installation_digest: settled.prepared_installation_digest,
        retirement_credential_recovery: settled.retirement_credential_recovery,
        ready_at: settled.ready_at,
        next_fence: settled.next_fence,
        attempts: settled.attempts,
        lease: settled.lease,
    };
}

// formal: core — Compare the held lease with the derived operation of the prepared Workspace. | Runner OperationContext and derived operation key | The key tree derives the operation name. | create_progress::rules::prepared_workspace_is_own
pub fn matches_prepared_workspace(ctx: &OperationContext, lease: &ActiveOpLease) -> bool {
    prepared_workspace_is_own(
        PreparedLease {
            operation_id: &lease.op_id,
            kind: lease.op_kind,
            fence: lease.op_fence,
            origin_fence: lease.originating_fence(),
            phase: lease.phase,
        },
        ctx.keys()
            .supervisor_operation_key("prepared-workspace")
            .as_str(),
        ctx.lease.originating_fence(),
    )
}

/// A prepared child publishes Ready only from its untouched admitted startup.
// formal: core — Judge the lease and the untouched start of a prepared Agent. | Layer 2 Agent aggregate | matches_prepared_agent judges the lease. | create_progress::rules::agent_is_unpublished
pub fn matches_unpublished_prepared_agent(agent: &Agent, lease: &ActiveOpLease) -> bool {
    agent_is_unpublished(
        StartingAgent {
            status: agent.status,
            stop_requested: agent.requested_stop_reason.is_some(),
            has_conversation: agent.conversation.conversation_id.is_some(),
            has_runtime_generation: agent.conversation.runtime_generation.is_some(),
        },
        || matches_prepared_agent(agent, lease),
    )
}

/// The retained first-command binding still names the admitted profile.
/// Check the publication's profile before the shared reader hydrates it.
// formal: blocked — Decode the stored profile and compare it before the Agent is read. | BSON and Serde | Decided by create_progress::rules::published_profile. | create_progress::a_published_agent_keeps_its_profile
pub fn read_prepared_publication_agent(
    row: &Document,
    expected: &AgentProfileSnapshot,
    read_agent: impl FnOnce(&Document) -> Result<Agent, SandboxStoreError>,
) -> Result<Agent, SandboxStoreError> {
    let profile = row
        .get_document("record")
        .and_then(|record| record.get_document("profile"))
        .map_err(corrupt)?;
    let profile: AgentProfileSnapshot =
        bson::deserialize_from_document(profile.clone()).map_err(corrupt)?;
    let compared = published_profile(
        &profile,
        expected,
        |stored, expected| stored == expected,
        &profile.digest,
        || content_digest(&profile.content).map_err(corrupt),
    )?;
    match compared {
        PublishedProfile::Same => read_agent(row),
        PublishedProfile::Changed => Err(SandboxStoreError::Conflict),
        PublishedProfile::Corrupt => Err(SandboxStoreError::Corrupt(
            "Agent profile digest disagrees with its content".into(),
        )),
    }
}

// formal: blocked — Keep the text of the driver's error. | MongoDB driver error | No choice here. | create_progress::an_unanswered_read_confirms_nothing
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

// formal: blocked — Keep the text of the decoder's error. | BSON and Serde errors | No choice here. | create_progress::a_published_agent_keeps_its_profile
fn corrupt(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

// formal: blocked — Keep the driver's error apart from an invalid write. | MongoDB driver error | No choice here. | create_progress::only_an_executing_create_records_its_dispatch
fn refused_write(error: GuardedWriteError) -> SandboxStoreError {
    match error {
        GuardedWriteError::Mongo(error) => unavailable(error),
        GuardedWriteError::Invalid(message) => SandboxStoreError::Corrupt(message),
    }
}
