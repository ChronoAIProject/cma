use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use cma_core_store::retained_provider_readback::revive_readback_rules::{
    retained_target, RetainedTarget,
};
use cma_core_store::retained_provider_readback::transition_permit_rules::{
    dispatch_open, qualified_permit_route, stored_permit_use, PermitGeneration, PermitPurpose,
    PermitRuntime, StoredPermitUse,
};
use cma_core_store::retained_provider_readback::{
    check_pause_provider_source, check_provider_permit, permit_action, provider_image_matches,
    read_forward_provider_permit, ExpectedProviderPermit,
};
use cma_operation_runner::workspace::displacement::{
    resume_workspace_stop, WorkspaceResumeStop,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::{RuntimeTransitionAction, RuntimeTransitionPermit};
use mongodb::bson::{self, doc, Bson, Document};

use super::readback::retained_snapshot_matches;
use super::settlement::PermitCommitEvidence;
use super::{corrupt, db_unavailable, executing_before_deadline, guarded_error};

const WORKSPACE_RUNTIME_STOP: &str = "op_workspace_runtime_stop_v1";

impl MongoSandboxStore {
    /// Reconcile a committed Op 7 Resume before a replacement receiver is
    /// published, including after dispatch during executing recovery or rollback.
    pub(crate) async fn read_revive_resume_replay(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<RuntimeTransitionPermit>, SandboxStoreError> {
        let mut evidence = doc! {"op_runtime_transition_permit": {"$exists": true}};
        if dispatch_open(ctx.lease.phase) {
            evidence.insert("op_revive_rollback_suspend_permit", doc! {"$exists": false});
        }
        let Some((sandbox, row)) = self.read_revive_provider_source(ctx, evidence).await? else {
            return Ok(None);
        };
        let source = sandbox
            .retained_runtime_binding()
            .ok_or(SandboxStoreError::Conflict)?;
        let permit = read_forward_permit(
            ctx,
            &sandbox,
            source,
            &row,
            layer3_adapter::RuntimeTransitionAction::Resume,
            "revive.resume",
        )?;
        if resume_workspace_stop(
            dispatch_open(ctx.lease.phase),
            permit.action == RuntimeTransitionAction::Resume,
            sandbox.is_runtime_loss_revive(&ctx.lease),
            false,
            None,
        ) == WorkspaceResumeStop::ObservePins {
            return match self.retained_transition_permit(ctx, &sandbox, None).await? {
                Confirmed::Replayed(Some(current)) if current == permit => Ok(Some(current)),
                _ => Err(SandboxStoreError::Conflict),
            };
        }
        Ok(Some(permit))
    }

    /// Recover the admitted Suspend after the original boot has stopped.
    // formal: blocked — Route the pinned runtime and validate its Home before reading the retained permit. | MongoDB driver | cma_core_store::retained_provider_readback::revive_readback_rules::retained_target selects the original Pause runtime before the guarded read and typed permit check. | store::sandbox_controls::atomic_pause_revive::command::tests::pause_suspend_replay_qualifies_the_persisted_permit
    pub(crate) async fn read_pause_suspend_replay(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<RuntimeTransitionPermit>, SandboxStoreError> {
        let Some(RetainedTarget::Pause(target)) = retained_target(
            MajorOpKind::PauseSandbox,
            &ctx.quiescence_target,
            ctx.runtime_generation,
        ) else {
            return Ok(None);
        };
        let Some((sandbox, row)) = self
            .read_retained_provider_row(
                ctx,
                MajorOpKind::PauseSandbox,
                SandboxStatus::Pausing,
                doc! {"op_runtime_transition_permit": {"$exists": true}},
            )
            .await?
        else {
            return Ok(None);
        };
        let source = check_pause_provider_source(&sandbox, &row, &target)?;
        read_forward_permit(
            ctx,
            &sandbox,
            source,
            &row,
            layer3_adapter::RuntimeTransitionAction::Suspend,
            "pause.suspend",
        )
        .map(Some)
    }

    /// Recover the original provider version or reserve the proposed version
    /// before the first runtime mutation. Only the committed version can be used.
    pub(crate) async fn retained_transition_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.retained_permit(ctx, expected, proposed, PermitPurpose::Forward, None)
            .await
    }

    // formal: blocked — Carry the qualified predecessor into the existing forward permit transaction. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::runtime_loss_resume_retains_the_original_workspace_stop
    pub(crate) async fn retained_runtime_loss_resume_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: &RuntimeTransitionPermit,
        stopped: &layer3_adapter::RetainedStartupPolicyPredecessor,
        captured: &layer3_adapter::RetainedRuntimePod,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.retained_permit(
            ctx,
            expected,
            Some(proposed),
            PermitPurpose::Forward,
            Some((stopped, captured)),
        )
        .await
    }

    pub(crate) async fn retained_revive_rollback_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        self.retained_permit(ctx, expected, proposed, PermitPurpose::ReviveRollback, None)
            .await
    }

    // formal: blocked — Qualify the request and route before reading or settling the exact retained permit. | MongoDB transaction | cma_core_store::retained_provider_readback::transition_permit_rules::qualified_permit_route selects the route and cma_core_store::retained_provider_readback::transition_permit_rules::stored_permit_use selects how to use the locked permit. | store::sandbox_controls::atomic_pause_revive::command::tests::pause_suspend_replay_qualifies_the_persisted_permit
    async fn retained_permit(
        &self,
        ctx: &OperationContext,
        expected: &Sandbox,
        proposed: Option<&RuntimeTransitionPermit>,
        purpose: PermitPurpose,
        stopped: Option<(
            &layer3_adapter::RetainedStartupPolicyPredecessor,
            &layer3_adapter::RetainedRuntimePod,
        )>,
    ) -> Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError> {
        use crate::store::sandbox_mongo::start_transaction;
        use crate::store::work_schema::sandbox_phase_filter;

        let Some(route) = qualified_permit_route(
            &ctx.resource,
            ctx.sandbox_id.as_str(),
            expected.id.as_str(),
            purpose,
            proposed,
            ctx.lease.op_kind,
            ctx.lease.phase,
            (
                ctx.runtime_generation,
                expected.lifecycle.runtime_generation_high_water,
            ),
        ) else {
            return Ok(Confirmed::Superseded);
        };
        let source = match route.source {
            PermitRuntime::Current => expected.runtime.as_ref(),
            PermitRuntime::Suspended => expected.lifecycle.suspended_runtime.as_deref(),
        }
        .ok_or(SandboxStoreError::Conflict)?;
        let controller = expected
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.receipt.as_ref())
            .and_then(|receipt| receipt.native_authority.as_ref())
            .ok_or(SandboxStoreError::Conflict)?;
        let (status, field) = (route.status, route.field);
        let key = ctx.keys().supervisor_operation_key(route.effect);
        let expected_permit = ExpectedProviderPermit {
            operation_id: key.as_str(),
            action: route.action,
            runtime_id: &source.runtime_id,
            generation: match route.generation {
                PermitGeneration::Source => source.provision_generation,
                PermitGeneration::Operation => Some(ctx.runtime_generation),
            },
            controller_uid: &controller.sandbox_uid,
        };
        let validate = |permit: &RuntimeTransitionPermit| -> Result<(), ApplyError> {
            check_provider_permit(permit, &expected_permit).map_err(ApplyError::Domain)
        };
        let stopped_proof = stopped
            .map(|(predecessor, pod)| {
                Ok::<_, bson::error::Error>(Bson::Document(doc! {
                    "predecessor": bson::serialize_to_bson(predecessor)?,
                    "pod": bson::serialize_to_bson(pod)?,
                }))
            })
            .transpose()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let mut session = self.client.start_session().await.map_err(db_unavailable)?;
        start_transaction(&mut session)
            .await
            .map_err(db_unavailable)?;
        let staged = async {
            let id = ctx.resource_id();
            match check_fence(&self.sandboxes, &mut session, id, ctx.lease.op_fence)
                .await
                .map_err(guarded_error)?
            {
                FenceCheck::Current => {}
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            }
            let mut predicate = sandbox_phase_filter(status.as_str(), ctx, ctx.lease.phase, true)
                .map_err(ApplyError::Domain)?;
            if dispatch_open(ctx.lease.phase) {
                predicate.insert(
                    "$and",
                    [doc! {
                        "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] }
                    }],
                );
            }
            let Some(row) = self
                .sandboxes
                .find_one(predicate.clone())
                .session(&mut session)
                .await
                .map_err(ApplyError::Driver)?
            else {
                return Ok(Confirmed::Superseded);
            };
            if !retained_snapshot_matches(&row, expected)? {
                return Ok(Confirmed::Superseded);
            }
            if !provider_image_matches(&row, &source.runtime_version) {
                return Err(corrupt(
                    "transition image disagrees with the retained runtime".into(),
                ));
            }
            let stored_value = row.get(field);
            let stored = stored_value
                .cloned()
                .map(bson::deserialize_from_bson::<RuntimeTransitionPermit>)
                .transpose()
                .map_err(|error| corrupt(error.to_string()))?;
            if let Some(permit) = &stored {
                validate(permit)?;
            }
            // Forward permits stay immutable. Only rollback of the same
            // successor can replace its recorded provider version.
            match stored_permit_use(purpose, stored.as_ref(), proposed, |current, next| {
                current == next
            }) {
                StoredPermitUse::Replay => {
                    if let Some(permit) = &stored {
                        // The rollback uses the original permit to prevent an effect.
                        // A forward Resume must also have the original physical stop.
                        let forward = dispatch_open(ctx.lease.phase);
                        let resume = permit.action == RuntimeTransitionAction::Resume;
                        let runtime_loss = expected.is_runtime_loss_revive(&ctx.lease);
                        if resume_workspace_stop(forward, resume, runtime_loss, false, None)
                            == WorkspaceResumeStop::ObservePins
                        {
                            let pending = crate::store::work_publication::workspace::displacement::needs_runtime_loss_evidence(
                                self, &mut session, expected,
                                Some((&ctx.lease, permit, row.get(WORKSPACE_RUNTIME_STOP))),
                            ).await?;
                            if resume_workspace_stop(forward, resume, runtime_loss, false, Some(pending))
                                != WorkspaceResumeStop::Admit
                            {
                                return Err(ApplyError::Domain(SandboxStoreError::Unavailable(
                                    "Workspace predecessor observation is pending".into(),
                                )));
                            }
                        }
                    }
                    return Ok(Confirmed::Replayed(stored));
                }
                StoredPermitUse::Reserve => {}
                StoredPermitUse::Replace => {
                    predicate.insert(field, stored_value.cloned());
                }
            }
            let Some(permit) = proposed else {
                return Ok(Confirmed::Replayed(None));
            };
            validate(permit)?;
            let resume = permit.action == RuntimeTransitionAction::Resume;
            let runtime_loss = expected.is_runtime_loss_revive(&ctx.lease);
            let has_evidence = stopped.is_some();
            let mut decision = resume_workspace_stop(true, resume, runtime_loss, has_evidence, None);
            if decision == WorkspaceResumeStop::ObservePins {
                let pinned =
                    crate::store::work_publication::workspace::displacement::needs_runtime_loss_evidence(
                        self, &mut session, expected, None,
                    ).await?;
                decision = resume_workspace_stop(true, resume, runtime_loss, has_evidence, Some(pinned));
            }
            if decision != WorkspaceResumeStop::Admit {
                return Err(ApplyError::Domain(SandboxStoreError::Unavailable(
                    "Workspace predecessor observation is pending".into(),
                )));
            }
            let encoded =
                bson::serialize_to_bson(permit).map_err(|error| corrupt(error.to_string()))?;
            let mut fields = doc! {field: encoded};
            if let Some(stopped_proof) = &stopped_proof {
                fields.insert(WORKSPACE_RUNTIME_STOP, stopped_proof.clone());
            }
            match transition_with_fence_where(
                &self.sandboxes,
                &mut session,
                id,
                ctx.lease.op_fence,
                status.as_str(),
                predicate,
                doc! {"$set": fields},
            )
            .await
            .map_err(guarded_error)?
            {
                TransitionOutcome::Applied => {
                    if let Some((stopped, captured)) = stopped {
                        crate::store::work_publication::workspace::displacement::retain_runtime_loss(
                            self, &mut session, expected, &ctx.lease, stopped, permit, captured,
                        ).await?;
                    }
                    Ok(Confirmed::Applied(Some(permit.clone())))
                }
                TransitionOutcome::StaleFence => Ok(Confirmed::StaleFence),
                TransitionOutcome::Superseded => Ok(Confirmed::Superseded),
            }
        }
        .await;
        self.settle_retained_write(&mut session, staged, |permit| {
            let mut held = sandbox_phase_filter(status.as_str(), ctx, ctx.lease.phase, true)?;
            if dispatch_open(ctx.lease.phase) {
                held.insert("$and", [executing_before_deadline()]);
            }
            let permit = bson::serialize_to_bson(permit)
                .map_err(|err| SandboxStoreError::Corrupt(err.to_string()))?;
            let replay = workspace_stop_commit_filter(held, field, &permit, stopped_proof.as_ref());
            let evidence = PermitCommitEvidence {
                field,
                permit,
                stop: stopped_proof
                    .as_ref()
                    .map(|proof| (WORKSPACE_RUNTIME_STOP, proof)),
            };
            Ok((replay, Some(evidence)))
        })
        .await
    }
}

// formal: blocked — Query the held operation with the permit and any staged stop. | BSON query expressions | Retain the held-operation and deadline predicates. BSON equality on the returned row confirms the write. | store::sandbox_controls::atomic_pause_revive::permits::tests::workspace_stop_readback_requires_exact_values
fn workspace_stop_commit_filter(
    mut held: Document,
    field: &str,
    permit: &Bson,
    stop: Option<&Bson>,
) -> Document {
    let Some(stop) = stop else {
        held.insert(field, permit.clone());
        return held;
    };
    let exact = doc! {"$expr": {"$and": [
        {"$eq": [format!("${field}"), {"$literal": permit.clone()}]},
        {"$eq": [format!("${WORKSPACE_RUNTIME_STOP}"), {"$literal": stop.clone()}]},
    ]}};
    doc! {"$and": [held, exact]}
}

// formal: blocked — Decode the original permit and check its actual provider coordinates before returning it. | BSON decoding | Pass the operation key, action, runtime generation and stored controller UID to the readback that calls cma_core_store::retained_provider_readback::rules::provider_permit_matches. | store::sandbox_controls::atomic_pause_revive::command::tests::pause_suspend_replay_qualifies_the_persisted_permit
fn read_forward_permit(
    ctx: &OperationContext,
    sandbox: &Sandbox,
    source: &layer2_core::sandbox::RuntimeBinding,
    row: &mongodb::bson::Document,
    action: RuntimeTransitionAction,
    effect: &str,
) -> Result<RuntimeTransitionPermit, SandboxStoreError> {
    let native = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.receipt.as_ref())
        .and_then(|receipt| receipt.native_authority.as_ref())
        .ok_or(SandboxStoreError::Conflict)?;
    let key = ctx.keys().supervisor_operation_key(effect);
    read_forward_provider_permit(
        row,
        &ExpectedProviderPermit {
            operation_id: key.as_str(),
            action: permit_action(action),
            runtime_id: &source.runtime_id,
            generation: source.provision_generation,
            controller_uid: &native.sandbox_uid,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::settlement::permit_readback_confirms;
    use mongodb::{bson::oid::ObjectId, error::Error, Client};

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn workspace_stop_readback_requires_exact_values() {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let client = Client::with_uri_str(uri).await.unwrap();
        let name = format!("workspace_stop_readback_{}", ObjectId::new());
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let sandboxes = &store.sandboxes;
        let mut session = client.start_session().await.unwrap();
        let field = "op_runtime_transition_permit";
        let permit_value = |generation| {
            Bson::Document(doc! {"operation_id": "resume-1", "generation": generation})
        };
        let stop_value = |predecessor_generation, pod_generation, pod_uid| {
            Bson::Document(doc! {
                "predecessor": {"uid": "member-a", "generation": predecessor_generation},
                "pod": {"pod_uid": pod_uid, "generation": pod_generation},
            })
        };
        let integer = Bson::Int64(7);
        let double = Bson::Double(7.0);
        let permit = permit_value(integer.clone());
        let proof = stop_value(integer.clone(), integer.clone(), "pod-a");
        let held =
            doc! {"_id": "sandbox-a", "op_fence": 3_i64, "$and": [executing_before_deadline()]};

        for (name, stored_permit, stored_proof, requires_stop, fence, deadline, qualified) in [
            ("exact pair", permit.clone(), Some(proof.clone()), true, 3_i64, i64::MAX, Some(true)),
            (
                "permit numeric type",
                permit_value(double.clone()),
                Some(proof.clone()),
                true,
                3,
                i64::MAX,
                Some(false),
            ),
            (
                "predecessor numeric type",
                permit.clone(),
                Some(stop_value(double.clone(), integer.clone(), "pod-a")),
                true,
                3,
                i64::MAX,
                Some(false),
            ),
            (
                "Pod numeric type",
                permit.clone(),
                Some(stop_value(integer.clone(), double, "pod-a")),
                true,
                3,
                i64::MAX,
                Some(false),
            ),
            (
                "permit array with required stop",
                Bson::Array(vec![permit.clone()]),
                Some(proof.clone()),
                true,
                3,
                i64::MAX,
                None,
            ),
            (
                "stop array",
                permit.clone(),
                Some(Bson::Array(vec![proof.clone()])),
                true,
                3,
                i64::MAX,
                None,
            ),
            ("null stop", permit.clone(), Some(Bson::Null), true, 3, i64::MAX, None),
            ("missing stop", permit.clone(), None, true, 3, i64::MAX, None),
            (
                "wrong stop",
                permit.clone(),
                Some(stop_value(integer.clone(), integer, "pod-b")),
                true,
                3,
                i64::MAX,
                None,
            ),
            ("wrong fence", permit.clone(), Some(proof.clone()), true, 4, i64::MAX, None),
            ("expired deadline", permit.clone(), Some(proof.clone()), true, 3, 0, None),
            (
                "permit array without required stop",
                Bson::Array(vec![permit.clone()]),
                None,
                false,
                3,
                i64::MAX,
                Some(false),
            ),
            ("exact permit alone", permit.clone(), None, false, 3, i64::MAX, Some(true)),
        ] {
            let mut row = doc! {
                "_id": "sandbox-a", "op_fence": fence,
                "op_lease": {"deadline_at_ms": deadline}, field: stored_permit,
            };
            if let Some(proof) = stored_proof {
                row.insert(WORKSPACE_RUNTIME_STOP, proof);
            }
            sandboxes
                .replace_one(doc! {"_id": "sandbox-a"}, row)
                .upsert(true)
                .session(&mut session)
                .await
                .unwrap();
            let stop = requires_stop.then_some(&proof);
            let predicate = workspace_stop_commit_filter(held.clone(), field, &permit, stop);
            let lost = Error::custom("unknown fixture commit");
            let unavailable = lost.to_string();
            let observed = match store
                .read_sandbox_operation_commit(&session, predicate, lost)
                .await
            {
                Ok(row) => Some(row),
                Err(SandboxStoreError::Unavailable(message)) if message == unavailable => None,
                Err(error) => panic!("{name}: {error:?}"),
            };
            let evidence = PermitCommitEvidence {
                field,
                permit: permit.clone(),
                stop: stop.map(|proof| (WORKSPACE_RUNTIME_STOP, proof)),
            };
            assert_eq!(
                observed.as_ref().map(|row| permit_readback_confirms(Some(&evidence), row)),
                qualified,
                "{name}",
            );
        }
        client.database(&name).drop().await.unwrap();
    }
}
