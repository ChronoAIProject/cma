//! Guarded observations and dispatch markers for a cold create.
use super::*;
use cma_core_store::create_rollback::{
    prepared_startup::unpublished_prepared_startup, startup_operation_id,
};
use cma_operation_runner::fenced_timeout::create_terminal_store_rules::create_publication_timestamp;
use cma_operation_runner::fenced_timeout::prepared_child_publication_rules::{
    prepared_agent_profile, PreparedAgentProfile, PreparedAgentProfileStep,
};
use cma_operation_runner::fenced_timeout::prepared_store_postimage_rules::prepared_workspace_authority;
use layer2_core::profiles::AgentProfileSnapshot;
use layer2_core::sandbox::{lifecycle::ActiveOpLease, Agent};

#[cfg(test)]
#[path = "progress/prepared_startup_tests.rs"]
mod prepared_startup_tests;
#[path = "progress/save.rs"]
mod save;
#[cfg(test)]
impl MongoSandboxStore {
    pub(crate) async fn stage_prepared_create_fixture(
        &self,
        parent: &layer2_core::sandbox::Sandbox,
        at: &str,
        commit: bool,
    ) -> crate::sandbox::worker::fenced_timeout::OperationContext {
        use crate::store::sandbox_admission::atomic_create::{
            create_admission_context, insert_create_with_guard,
        };
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName};

        let admitted_at = mongodb::bson::DateTime::now();
        let ctx = create_admission_context(self, parent, true, None, admitted_at).unwrap();
        let name = SandboxAdmissionName::Allocate(parent.name.clone());
        let input = SandboxAdmission::new(parent.clone(), name.clone(), 1, at.to_owned()).unwrap();
        let row = crate::store::sandboxes::admitted_sandbox_document(
            parent,
            0,
            &name,
            &input.admission_fingerprint,
        )
        .unwrap();
        let mut session = self.client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        assert!(insert_create_with_guard(
            self,
            &mut session,
            parent,
            &ctx,
            row,
            None,
            admitted_at.timestamp_millis()
        )
        .await
        .is_ok());
        assert!(self
            .stage_prepared_create_children(parent, &ctx, None, at, &mut session)
            .await
            .is_ok());
        if commit {
            assert!(matches!(
                commit_transaction(&mut session).await,
                CommitOutcome::Committed
            ));
        } else {
            session.abort_guarded().await.unwrap();
        }
        ctx
    }
}

#[cfg(test)]
pub(in crate::store) fn retirement_slot_release() -> mongodb::bson::Document {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

    let lease = ActiveOpLease::successor(
        None,
        "fixture-retire".into(),
        MajorOpKind::RetireSandbox,
        "fixture-member".into(),
        0,
    )
    .unwrap();
    doc! {"$set": {
        "owner_slot_released": true,
        "owner_slot_release_origin": {"op_id": &lease.op_id, "op_fence": 1_i64},
        "op_lease": mongodb::bson::serialize_to_document(&lease).unwrap(),
    }}
}

impl MongoSandboxStore {
    /// A fenced unbound Home prevents compute dispatch. After the original
    /// deadline its sole PVC request may still be outstanding and needs a debt.
    pub(crate) async fn confirm_undispatched_create_rollback(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        let plain = cold_allocation_dispatch(ctx)?;
        if ctx.lease.phase != OpExecPhase::FencingRollback {
            return Err(SandboxStoreError::Conflict);
        }
        let authority =
            sandbox_phase_filter("provisioning", ctx, OpExecPhase::FencingRollback, true)?;
        let origin = signed(ctx.lease.originating_fence(), "originating_fence")
            .map_err(SandboxStoreError::Corrupt)?;
        let dispatch = format!("${ALLOCATION_DISPATCH}");
        let row = self
            .sandboxes
            .find_one(doc! {"$and": [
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
                                {"$eq": [{"$type": "$op_create_home_ack"}, "object"]},
                                {"$gte": [{"$toLong":"$$NOW"}, "$op_lease.deadline_at_ms"]},
                            ]},
                            {"$eq": [{"$type": "$op_create_provider_posts"}, "missing"]},
                        ]},
                    ]},
                    {"$eq": [{"$type": "$warm_pool_v2_claim_guard"}, "missing"]},
                    {"$eq": [{"$type": "$warm_pool_v2_detached_authority"}, "missing"]},
                    {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]},
                ]}},
            ]})
            .projection(doc! {ALLOCATION_DISPATCH:1, HOME_DISPATCH:1, HOME_SINGLE_SEND_ORIGIN:1, HOME_ACK:1, "owner":1, "record.lifecycle.home":1})
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let Some(row) = row else { return Ok(false) };
        if !row.contains_key(ALLOCATION_DISPATCH) {
            return Ok(true);
        }
        if home_dispatch::unbound_original(&row, ctx)?.is_none() {
            return Ok(false);
        }
        let owner = row
            .get_str("owner")
            .map_err(|_| SandboxStoreError::Conflict)?;
        Ok(!self
            .has_existing_v2_claim_guard_or_lease(ctx, owner)
            .await?)
    }

    /// A single majority-acknowledged CAS records possible provider dispatch.
    pub(crate) async fn begin_cold_create_allocation(
        &self,
        ctx: &OperationContext,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        self.record_cold_dispatch(
            ctx,
            ALLOCATION_DISPATCH,
            cold_allocation_dispatch(ctx)?,
            doc! {},
        )
        .await
    }

    /// Start the first dispatch with the one-send provider protocol.
    /// Older executing writers require the exact unversioned marker.
    pub(crate) async fn begin_journaled_cold_create_allocation(
        &self,
        ctx: &OperationContext,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        self.record_cold_dispatch(
            ctx,
            ALLOCATION_DISPATCH,
            journaled_cold_allocation_dispatch(ctx)?,
            doc! {},
        )
        .await
    }

    async fn record_cold_dispatch(
        &self,
        ctx: &OperationContext,
        field: &str,
        intent: Document,
        effect: Document,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        if ctx.lease.phase != OpExecPhase::Executing {
            return Err(SandboxStoreError::InvalidTransaction(
                "create allocation dispatch requires an executing lease",
            ));
        }
        let marker = format!("${field}");
        let authority = sandbox_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)?;
        let envelope = doc! {
            "$and": [
                authority,
                effect,
                {"$expr": {"$and": [
                    {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]},
                    {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
                    {"$or": [
                        {"$eq": [{"$type": &marker}, "missing"]},
                        {"$eq": [&marker, {"$literal": &intent}]},
                    ]},
                ]}},
            ],
        };
        let update = doc! {"$set": {field: intent}};
        let unavailable =
            |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
        let mut tx = self.client.start_session().await.map_err(unavailable)?;
        transition_with_fence_where(
            &self.sandboxes,
            &mut tx,
            ctx.sandbox_id.as_str(),
            ctx.lease.op_fence,
            "provisioning",
            envelope,
            update,
        )
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => unavailable(error),
            GuardedWriteError::Invalid(message) => SandboxStoreError::Corrupt(message),
        })
    }
}

pub(in crate::store) fn cold_home_dispatch(
    ctx: &OperationContext,
    request: &HomeVolumeRequest,
) -> Result<Document, SandboxStoreError> {
    if request.sandbox_id != ctx.sandbox_id.as_str() {
        return Err(SandboxStoreError::Conflict);
    }
    let mut marker = cold_allocation_dispatch(ctx)?;
    marker.insert("request_digest", request.computed_sha256());
    Ok(marker)
}

/// Recover the actual timestamp of the committed result so B1 can compare
/// the same mutation and companion receipt when the caller retries.
// formal: blocked — Read the original terminal row and decode its timestamp before selecting the exact replay time. | Async MongoDB and BSON | fenced_timeout::create_terminal_store_rules::create_publication_timestamp | a_settled_create_replays_by_reads_alone_after_its_deadline
pub(in crate::store) async fn create_publication_at(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    proposed: &str,
) -> Result<String, SandboxStoreError> {
    let fence = signed(ctx.lease.op_fence, "op_fence").map_err(SandboxStoreError::Corrupt)?;
    let row = store
        .sandboxes
        .find_one(doc! {
            "_id": ctx.sandbox_id.as_str(),
            "op_lease.op_id": &ctx.lease.op_id,
            "op_lease.op_fence": fence,
            "op_terminal_result.op_fence": fence,
        })
        .projection(doc! {CREATE_PUBLICATION_AT: 1})
        .read_concern(mongodb::options::ReadConcern::majority())
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let observed = row.as_ref().map(|row| row.get_str(CREATE_PUBLICATION_AT));
    create_publication_timestamp(proposed, observed)
        .map(str::to_owned)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

pub(in crate::store) fn settle_create_work(sandbox: &mut Sandbox, at: &str) {
    let mut settled = layer2_core::sandbox::SandboxWorkState::settled(at.to_owned());
    settled.execution = sandbox.work.execution;
    settled.authority_protocol = sandbox.work.authority_protocol;
    settled.prepared_installation_digest = sandbox.work.prepared_installation_digest.take();
    settled.next_fence = sandbox.work.next_fence;
    sandbox.work = settled;
}

pub(in crate::store) fn matches_prepared_workspace(
    ctx: &OperationContext,
    lease: &ActiveOpLease,
) -> bool {
    let expected = ctx.keys().supervisor_operation_key("prepared-workspace");
    prepared_workspace_authority(
        &lease.op_id,
        expected.as_str(),
        lease.op_kind,
        lease.op_fence,
        lease.originating_fence(),
        prepared_workspace_predecessor(ctx),
        lease.phase,
    )
}

// formal: blocked — Borrow the original Agent, lease and unopened conversation before qualifying the startup. | Layer 2 Agent and derived operation key | create_rollback::prepared_startup::unpublished_prepared_startup | store::sandbox_admission::atomic_create::progress::prepared_startup_tests::unpublished_startup_uses_the_real_agent_and_lease
pub(in crate::store) fn matches_unpublished_prepared_agent(
    agent: &Agent,
    lease: &ActiveOpLease,
) -> bool {
    let expected = startup_operation_id(&agent.origin, &agent.owner, &agent.creation_key);
    unpublished_prepared_startup(
        &expected,
        &lease.observe(),
        agent.status,
        agent.requested_stop_reason.as_ref(),
        agent.conversation.conversation_id.as_deref(),
        agent.conversation.runtime_generation,
    )
}

// formal: blocked — Decode the original profile pair, recompute a differing profile’s digest and read the Agent only on the admitted profile. | BSON and profile digest | fenced_timeout::prepared_child_publication_rules::prepared_agent_profile | sandbox::worker_tests::execution_tests::b2_mongo_contracts::prepared_publication_tests::prepared_publication_classifies_replacement_profile_digest_before_agent_read
pub(in crate::store) fn read_prepared_publication_agent(
    row: &Document,
    expected: &AgentProfileSnapshot,
) -> Result<layer2_core::sandbox::Agent, SandboxStoreError> {
    // The retained first-command binding still names the admitted profile.
    // Check the publication's profile before the shared reader hydrates it.
    let profile = row
        .get_document("record")
        .and_then(|record| record.get_document("profile"))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let profile: AgentProfileSnapshot =
        mongodb::bson::deserialize_from_document(profile.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    match prepared_agent_profile(
        PreparedAgentProfile::Snapshot {
            admitted: expected,
            retained: &profile,
        },
        same_prepared_agent_profile,
    ) {
        PreparedAgentProfileStep::ReadAgent => crate::store::agents::read_agent(row),
        PreparedAgentProfileStep::CheckDigest => {
            let computed = layer2_core::profiles::content_digest(&profile.content)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            match prepared_agent_profile(
                PreparedAgentProfile::Digest {
                    recorded: &profile.digest,
                    computed: &computed,
                },
                same_prepared_agent_profile,
            ) {
                PreparedAgentProfileStep::Conflict => Err(SandboxStoreError::Conflict),
                PreparedAgentProfileStep::Corrupt => Err(SandboxStoreError::Corrupt(
                    "Agent profile digest disagrees with its content".into(),
                )),
                _ => unreachable!("a replacement profile digest only classifies its refusal"),
            }
        }
        _ => {
            unreachable!("an observed profile either admits the Agent reader or checks its digest")
        }
    }
}

// formal: blocked — Compare both complete profile snapshots before any digest verification. | Agent profile aggregate equality | fenced_timeout::prepared_child_publication_rules::prepared_agent_profile | sandbox::worker_tests::execution_tests::b2_mongo_contracts::prepared_publication_tests::prepared_publication_classifies_replacement_profile_digest_before_agent_read
fn same_prepared_agent_profile(
    admitted: &AgentProfileSnapshot,
    retained: &AgentProfileSnapshot,
) -> bool {
    admitted == retained
}

#[cfg(test)]
mod create_authority_tests {
    use crate::sandbox::worker::fenced_timeout::{
        OperationContext, OperationResource, QuiescenceTarget,
    };
    use crate::store::sandbox_admission::atomic_create::{
        cold_allocation_dispatch, create_slot_release,
    };
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use layer2_core::SandboxId;
    use mongodb::bson::doc;

    fn cold_create() -> OperationContext {
        let sandbox_id = SandboxId("sbx_fixture_create".into());
        OperationContext {
            lease: ActiveOpLease::successor(
                None,
                "fixture-create".into(),
                MajorOpKind::ProvisionSandbox,
                "fixture-member".into(),
                0,
            )
            .unwrap(),
            quiescence_target: QuiescenceTarget::Allocation {
                allocation_id: format!("sbx-{sandbox_id}"),
                claim: None,
                controller: None,
            },
            sandbox_id,
            resource: OperationResource::Sandbox,
            owner_epoch: 1,
            runtime_generation: 1,
            attempt: 0,
        }
    }

    #[test]
    fn prepared_workspace_rejects_a_foreign_operation_at_the_same_fence() {
        let ctx = cold_create();
        let expected = ctx.keys().supervisor_operation_key("prepared-workspace");
        let mut lease = ActiveOpLease::successor(
            None,
            expected.to_string(),
            MajorOpKind::CreateWorkspace,
            "fixture-member".into(),
            0,
        )
        .unwrap();
        assert!(super::matches_prepared_workspace(&ctx, &lease));
        lease.op_id = "foreign-workspace-operation".into();
        assert!(!super::matches_prepared_workspace(&ctx, &lease));
        lease.op_id = expected.to_string();
        lease.phase = OpExecPhase::FencingRollback;
        assert!(!super::matches_prepared_workspace(&ctx, &lease));
        lease.phase = OpExecPhase::Executing;
        let taken_over = lease.take_over("fixture-successor".into(), 6_000).unwrap();
        assert!(!super::matches_prepared_workspace(&ctx, &taken_over));
    }

    #[test]
    fn create_dispatch_and_slot_release_keep_the_original_fence() {
        let original = cold_create();
        let dispatch = cold_allocation_dispatch(&original).unwrap();
        assert_eq!(
            dispatch,
            doc! {
                "op_id": "fixture-create",
                "origin_fence": 1_i64,
                "allocation_id": "sbx-sbx_fixture_create",
                "runtime_generation": 1_i64,
            }
        );
        let mut successor = original.clone();
        successor.lease = original
            .lease
            .take_over("fixture-successor".into(), 6_000)
            .unwrap();
        assert_eq!(cold_allocation_dispatch(&successor).unwrap(), dispatch);
        assert!(create_slot_release(&successor).is_err());
        successor.lease.phase = OpExecPhase::FencingRollback;
        let release = create_slot_release(&successor).ok().unwrap();
        assert_eq!(
            release,
            doc! {
                "owner_slot_released": true,
                "owner_slot_release_origin": {"op_id": "fixture-create", "op_fence": 1_i64},
            }
        );
        successor.sandbox_id = SandboxId("sbx_other".into());
        assert!(cold_allocation_dispatch(&successor).is_err());
    }
}
