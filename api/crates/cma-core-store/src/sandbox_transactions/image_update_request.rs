use super::{
    conflict, corrupt, guarded, read_sandbox, rfc3339_from_millis, sandbox_replacement_fields,
    signed, ActiveImageUpdate, ApplyError, ImageUpdateIntent, ImageUpdateTarget, MongoSandboxStore,
    PausedImageUpdate,
};
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;
use cma_core_store::guarded::{
    check_fence, lifecycle_admission_filter, transition_with_fence_where, FenceCheck,
    TransitionOutcome,
};
use cma_core_store::sandbox_transactions::image_update_admission::{
    self, rules::AdmissionFence, ImageAdmissionWrite,
};
use cma_core_store::sandbox_transactions::image_update_followup::{
    FollowupAdmission, ImageUpdateFollowupStore, StagedFollowup,
};
use cma_core_store::sandbox_transactions::image_update_permits::reset_permits;
use cma_core_store::sandbox_transactions::recovery_pause::{ANCHOR_DISPATCH, TARGET_DISPATCH};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::{
    admit, ActiveOpLease, AdmissionDecision, AdmissionRequest, AdmissionState, MajorOpKind,
    SandboxStatus as OperationStatus,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEventKind, SandboxReviveCause, SandboxStatus};
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::ClientSession;

impl ImageUpdateFollowupStore for MongoSandboxStore {
    fn decode_sandbox(&self, row: &Document) -> Result<Sandbox, SandboxStoreError> {
        read_sandbox(row)
    }

    fn server_time_ms(&self) -> BoxFuture<'_, Result<i64, SandboxStoreError>> {
        Box::pin(async move {
            self.sandbox_phases(SandboxStatus::Active.as_str())
                .server_time_ms()
                .await
        })
    }

    fn stage_followup<'a>(
        &'a self,
        session: &'a mut ClientSession,
        expected: &'a Sandbox,
        admission: FollowupAdmission<'a>,
    ) -> BoxFuture<'a, mongodb::error::Result<StagedFollowup>> {
        Box::pin(async move {
            let scope = TransactionScope::start(session).await?;
            let staged = self
                .stage_image_update_followup(
                    scope,
                    expected,
                    admission.owner_member,
                    admission.owner_epoch,
                    admission.admitted_at_ms,
                )
                .await;
            Ok(staged.map(|staged| staged.map(|(_, rotating, lease)| (rotating, lease))))
        })
    }

    fn wake_admission(&self) {
        self.sandbox_admitted.notify_one();
    }
}

impl MongoSandboxStore {
    /// Stage the exact Active admission and child parking in one scope.
    /// The caller retains the session to write its own receipt before commit.
    pub(in crate::store) async fn stage_active_image_update_with_agents<'session>(
        &self,
        scope: TransactionScope<'session>,
        expected: &Sandbox,
        request: ActiveImageUpdate<'_>,
    ) -> Result<
        (
            &'session mut ClientSession,
            Sandbox,
            ActiveOpLease,
            ImageUpdateTarget,
        ),
        ApplyError,
    > {
        self.stage_active_image_update_with_evidence(scope, expected, request, None)
            .await
    }

    /// Stage the maintenance evidence in the same admission as the child parking.
    pub(in crate::store) async fn stage_active_image_update_with_evidence<'session>(
        &self,
        mut scope: TransactionScope<'session>,
        expected: &Sandbox,
        request: ActiveImageUpdate<'_>,
        evidence: Option<&Sandbox>,
    ) -> Result<
        (
            &'session mut ClientSession,
            Sandbox,
            ActiveOpLease,
            ImageUpdateTarget,
        ),
        ApplyError,
    > {
        let at = request.at;
        let (next, lease, target) = scope
            .stage_active_image_update(self, expected, request, evidence)
            .await?;
        let session = self
            .park_idle_retained_update_agents(scope, &next, &lease, at)
            .await?;
        Ok((session, next, lease, target))
    }

    /// Redrive the admitted target after the original-image Revive publishes.
    /// The caller commits this session before waking the Op 8 dispatcher.
    pub(in crate::store) async fn stage_image_update_followup<'session>(
        &self,
        mut scope: TransactionScope<'session>,
        expected: &Sandbox,
        owner_member: &str,
        owner_epoch: u64,
        admitted_at_ms: i64,
    ) -> Result<Option<(&'session mut ClientSession, Sandbox, ActiveOpLease)>, ApplyError> {
        let Some(target_image) = expected.pending_followup_update() else {
            return Ok(None);
        };
        if expected.status != SandboxStatus::Active {
            return Ok(None);
        }
        let Some(lease) = expected
            .operation_lease()
            .filter(|lease| lease.op_kind == MajorOpKind::ReviveSandbox)
        else {
            return Err(conflict());
        };
        let row = scope
            .find_one(
                &self.sandboxes,
                doc! {
                    "_id": expected.id.as_str(),
                    "owner": expected.owner.as_str(),
                    "status": "active",
                    "op_lease.op_id": &lease.op_id,
                    "pending_followup_update": target_image,
                },
            )
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        let intent = read_image_update_intent(&row)?.ok_or_else(conflict)?;
        let operation_id = followup_operation_id(expected, lease);
        let at = rfc3339_from_millis(admitted_at_ms)?;
        let (session, next, lease, _) = self
            .stage_active_image_update_with_agents(
                scope,
                expected,
                ActiveImageUpdate {
                    request_id: &intent.request_id,
                    operation_id: &operation_id,
                    target_image,
                    owner_member,
                    owner_epoch,
                    admitted_at_ms,
                    at: &at,
                },
            )
            .await?;
        Ok(Some((session, next, lease)))
    }

    /// Check the accepted request before resolving a current release or trying
    /// to admit another Revive. Only the contracts replay an accepted request
    /// directly; production replays it through Sandbox maintenance.
    #[cfg(test)]
    pub(in crate::store) async fn replay_paused_image_update(
        &self,
        session: &mut ClientSession,
        sandbox: &layer2_core::SandboxId,
        owner: &layer2_core::SubjectId,
        request_id: &str,
        target_image: &str,
    ) -> Result<Option<(Sandbox, ImageUpdateIntent)>, ApplyError> {
        let Some(row) = self
            .sandboxes
            .find_one(doc! { "_id": sandbox.as_str(), "owner": owner.as_str() })
            .session(session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(None);
        };
        let current = read_sandbox(&row).map_err(ApplyError::Domain)?;
        let Some(intent) = read_image_update_intent(&row)? else {
            return Ok(None);
        };
        if intent.request_id != request_id {
            return Ok(None);
        }
        if intent.target_image != target_image {
            return Err(conflict());
        }
        Ok(Some((current, intent)))
    }

    /// Admit the original image through Op 7. Only the qualified target and
    /// parent request are retained for the separate Active-to-Rotating CAS.
    pub(in crate::store) async fn stage_paused_image_update(
        &self,
        session: &mut ClientSession,
        current: &Sandbox,
        request: PausedImageUpdate<'_>,
    ) -> Result<(Sandbox, ActiveOpLease, ImageUpdateIntent), ApplyError> {
        let original = current
            .retained_runtime_binding()
            .filter(|runtime| {
                crate::agent_lifecycle::valid_immutable_image(&runtime.runtime_version)
                    && runtime.runtime_version != request.target_image
            })
            .ok_or_else(conflict)?;
        if current.status != SandboxStatus::Paused
            || request.request_id.is_empty()
            || request.first_leg_id.is_empty()
            || request.request_id == request.first_leg_id
            || !crate::agent_lifecycle::valid_immutable_image(request.target_image)
        {
            return Err(conflict());
        }
        let (mut next, lease) = self
            .admit_same_image_revive_at(
                session,
                current,
                SameImageRevive {
                    operation_id: request.first_leg_id,
                    owner_member: request.owner_member,
                    owner_epoch: request.owner_epoch,
                    cause: SandboxReviveCause::ExplicitRequest,
                    at: request.at,
                    pending_followup_update: Some(request.target_image),
                },
                Some(request.admitted_at_ms),
            )
            .await?;
        debug_assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
        let intent = ImageUpdateIntent {
            request_id: request.request_id.into(),
            target_image: request.target_image.into(),
            original_image: original.runtime_version.clone(),
            first_leg_id: lease.op_id.clone(),
            first_leg_fence: signed(lease.originating_fence(), "image update revive fence")
                .map_err(corrupt)?,
        };
        let encoded =
            bson::serialize_to_document(&intent).map_err(|error| corrupt(error.to_string()))?;
        let epoch = signed(request.owner_epoch, "image update owner epoch").map_err(corrupt)?;
        let epoch_guard = if epoch == 0 {
            doc! { "$in": [{ "$type": "$owner_epoch" }, ["missing", "null"]] }
        } else {
            doc! { "$eq": ["$owner_epoch", epoch] }
        };
        let exact_lease =
            bson::serialize_to_bson(&lease).map_err(|error| corrupt(error.to_string()))?;
        let predicate = doc! {
            "owner": current.owner.as_str(),
            "revision": signed(next.revision, "image update revive revision").map_err(corrupt)?,
            "pending_followup_update": request.target_image,
            "$expr": { "$and": [
                epoch_guard,
                { "$eq": ["$op_lease", { "$literal": exact_lease }] },
                { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.lease_until_ms"] },
                { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] },
            ] },
        };
        let mut fields = doc! { "op_image_update_intent": encoded };
        let mut absent = bson::Document::new();
        if let Some(evidence) = request.evidence {
            copy_maintenance_evidence(&mut next, evidence);
            let lifecycle = bson::serialize_to_document(&next.lifecycle)
                .map_err(|error| corrupt(error.to_string()))?;
            fields.insert(
                "document_schema_version",
                crate::store::work_schema::sandbox_version(&next),
            );
            // An absent field stays absent, exactly as the aggregate serializes
            // it: the envelope reader treats a present key as migration state.
            for field in [
                "runtime_update",
                "runtime_migration_admission",
                "custom_runtime",
            ] {
                let path = format!("record.lifecycle.{field}");
                match lifecycle.get(field) {
                    Some(value) => fields.insert(path, value.clone()),
                    None => absent.insert(path, ""),
                };
            }
            next.validate()
                .map_err(|error| corrupt(error.to_string()))?;
        }
        let mut mutation = doc! { "$set": fields };
        if !absent.is_empty() {
            mutation.insert("$unset", absent);
        }
        let outcome = transition_with_fence_where(
            &self.sandboxes,
            session,
            current.id.as_str(),
            lease.op_fence,
            "reviving",
            predicate,
            mutation,
        )
        .await
        .map_err(guarded)?;
        match outcome {
            TransitionOutcome::Applied => Ok((next, lease, intent)),
            TransitionOutcome::StaleFence => Err(conflict()),
            TransitionOutcome::Superseded => {
                Err(image_update_admission::superseded(SandboxStatus::Reviving))
            }
        }
    }

    /// The caller fences the qualified release before passing the captured
    /// Active row. This write shares the session with participant fencing.
    pub(in crate::store) async fn stage_active_image_update(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: ActiveImageUpdate<'_>,
        evidence: Option<&Sandbox>,
    ) -> Result<(Sandbox, ActiveOpLease, ImageUpdateTarget), ApplyError> {
        let row = self
            .sandboxes
            .find_one(doc! { "_id": expected.id.as_str(), "owner": expected.owner.as_str() })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let current = read_sandbox(&row).map_err(ApplyError::Domain)?;
        if current != *expected
            || current.status != SandboxStatus::Active
            || current.in_flight_operation().is_some()
            || current.credential.pending.is_some()
            || request.request_id.is_empty()
            || request.operation_id.is_empty()
            || request.owner_member.is_empty()
            || request.admitted_at_ms <= 0
            || request.owner_epoch == 0
            || !crate::agent_lifecycle::valid_immutable_image(request.target_image)
            || admit(
                AdmissionState::new(OperationStatus::Active),
                AdmissionRequest::Update {
                    target_image: request.target_image,
                },
            ) != AdmissionDecision::Admit
        {
            return Err(conflict());
        }
        // Credential delivery can acquire a grant without changing the
        // aggregate revision. Read its custody in the parent write transaction.
        let idle = self
            .sandboxes
            .find_one(doc! {
                "_id": current.id.as_str(),
                "channel_reuse_cleanup_execution": { "$exists": false },
                "$expr": { "$or": [
                    { "$in": [{ "$type": "$credential_maintenance" }, ["missing", "null"]] },
                    { "$and": [
                        { "$in": [{ "$type": "$credential_maintenance.lease_until_ms" }, ["int", "long"]] },
                        { "$lte": ["$credential_maintenance.lease_until_ms", { "$toLong": "$$NOW" }] },
                    ] },
                ] },
            })
            .projection(doc! { "_id": 1 })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .is_some();
        if !idle {
            return Err(conflict());
        }
        let epoch = signed(request.owner_epoch, "image update owner epoch").map_err(corrupt)?;
        let observed_epoch = match row.get("owner_epoch") {
            Some(Bson::Int64(actual)) => Some(*actual),
            Some(Bson::Int32(actual)) => Some(i64::from(*actual)),
            None => Some(1),
            _ => None,
        };
        if observed_epoch != Some(epoch) {
            return Err(conflict());
        }
        let receiver_epoch =
            image_update_admission::receiver_epoch(&row, &current, request.owner_member, epoch)?;
        let original = current
            .runtime
            .as_ref()
            .filter(|runtime| {
                !runtime.runtime_id.is_empty()
                    && runtime
                        .boot_id
                        .as_ref()
                        .is_some_and(|boot| !boot.is_empty())
                    && runtime
                        .provision_generation
                        .is_some_and(|generation| generation > 0)
                    && crate::agent_lifecycle::valid_immutable_image(&runtime.runtime_version)
                    && runtime.runtime_version != request.target_image
            })
            .ok_or_else(conflict)?;
        if let Some(target) = current.pending_followup_update() {
            let intent = read_image_update_intent(&row)?.ok_or_else(conflict)?;
            let first = current.operation_lease().ok_or_else(conflict)?;
            let first_fence =
                signed(first.op_fence, "image update revive write fence").map_err(corrupt)?;
            if target != request.target_image
                || intent.target_image != target
                || intent.original_image != original.runtime_version
                || intent.request_id != request.request_id
                || first.op_kind != MajorOpKind::ReviveSandbox
                || first.op_id != intent.first_leg_id
                || row.get_str("op_committed_phase").ok() != Some("executing")
                || row
                    .get_document("op_terminal_result")
                    .and_then(|result| result.get_i64("op_fence"))
                    .ok()
                    != Some(first_fence)
                || request.operation_id != followup_operation_id(&current, first)
                || signed(first.originating_fence(), "image update revive fence")
                    .map_err(corrupt)?
                    != intent.first_leg_fence
            {
                return Err(conflict());
            }
        }
        let claim = current
            .lifecycle
            .home
            .as_ref()
            .filter(|home| !home.released && home.receipt.is_some())
            .and_then(|home| home.retained_native_claim())
            .filter(|claim| !claim.uid.is_empty() && !claim.resource_version.is_empty())
            .ok_or_else(conflict)?;
        let generation = current
            .lifecycle
            .runtime_generation_high_water
            .max(original.provision_generation.unwrap_or_default())
            .checked_add(1)
            .ok_or_else(conflict)?;
        let lease = ActiveOpLease::successor(
            current.operation_lease(),
            request.operation_id.into(),
            MajorOpKind::UpdateSandboxImage,
            request.owner_member.into(),
            request.admitted_at_ms,
        )
        .ok_or_else(conflict)?;
        let target = ImageUpdateTarget {
            request_id: request.request_id.into(),
            operation_id: lease.op_id.clone(),
            origin_fence: lease.originating_fence(),
            target_image: request.target_image.into(),
            original: original.clone(),
            generation,
        };
        self.fence_image_update_idle(&current, request.at, session)
            .await?;
        let mut next = current.clone();
        next.transition(SandboxStatus::Rotating, request.at.into(), None)
            .map_err(|_| conflict())?;
        next.hydrate_operation_lease(Some(lease.clone()));
        next.hydrate_pending_followup_update(None)
            .map_err(|_| conflict())?;
        next.lifecycle.runtime_generation_high_water = generation;
        next.lifecycle.rollback_image = Some(target.original.runtime_version.clone());
        if let Some(evidence) = evidence {
            copy_maintenance_evidence(&mut next, evidence);
        }
        if current.pending_followup_update() == Some(request.target_image) {
            if let Some(retained) = next
                .lifecycle
                .runtime_update
                .as_mut()
                .and_then(|state| state.request.as_mut())
                .filter(|retained| retained.target_version == request.target_image)
            {
                if retained.is_terminal() || retained.failure.is_some() {
                    return Err(conflict());
                }
                retained.started_at = Some(request.at.into());
            }
        }
        next.validate()
            .map_err(|error| corrupt(error.to_string()))?;
        let mut fields = sandbox_replacement_fields(&next).map_err(ApplyError::Domain)?;
        fields.remove("pending_followup_update");
        let shard = i32::from(layer2_core::sandbox_shard_id(current.id.as_str()));
        fields.extend(doc! {
            "shard_id": shard,
            "owner_epoch": receiver_epoch,
            "runtime_generation": signed(generation, "image update generation").map_err(corrupt)?,
            "runtime_image": &original.runtime_version,
            "op_attempt": 0_i64,
            "rollback_image": &original.runtime_version,
            "op_image_update_target": bson::serialize_to_document(&target).map_err(|error| corrupt(error.to_string()))?,
            "op_quiescence_target": {
                "kind": "allocation",
                "allocation_id": current.id.as_str(),
                "claim": { "uid": &claim.uid, "resource_version": &claim.resource_version },
                "controller": Bson::Null,
            },
        });
        let mut reset = reset_permits();
        reset.extend(doc! {
            "op_retry_at_ms": "",
            "op_rollback_cause": "",
            "op_image_update_rollback": "",
            TARGET_DISPATCH: "",
            ANCHOR_DISPATCH: "",
            "pending_followup_update": "",
        });
        self.core()
            .stage_active_image_admission(
                session,
                ImageAdmissionWrite {
                    current: &current,
                    row: &row,
                    lease: &lease,
                    epoch,
                    fields,
                    reset,
                },
                |id, fence, status, predicate| {
                    lifecycle_admission_filter(id, fence, status, predicate).map_err(guarded)
                },
                |collection, session, id, fence| async move {
                    check_fence(&collection, session, id, fence)
                        .await
                        .map(|result| match result {
                            FenceCheck::StaleFence => AdmissionFence::Stale,
                            FenceCheck::Current => AdmissionFence::Current,
                            FenceCheck::Superseded => AdmissionFence::Superseded,
                        })
                        .map_err(guarded)
                },
            )
            .await?;
        crate::store::sandbox_usage::save::record_saved(self, session, &next, current.revision)
            .await?;
        crate::store::sandbox_events::append_in_transaction(
            self,
            session,
            &current.id,
            next.updated_at.clone(),
            SandboxEventKind::StatusChanged {
                from: current.status,
                to: next.status,
            },
        )
        .await?;
        Ok((next, lease, target))
    }
}

fn copy_maintenance_evidence(next: &mut Sandbox, evidence: &Sandbox) {
    next.lifecycle
        .runtime_update
        .clone_from(&evidence.lifecycle.runtime_update);
    next.lifecycle
        .runtime_migration_admission
        .clone_from(&evidence.lifecycle.runtime_migration_admission);
    next.lifecycle
        .custom_runtime
        .clone_from(&evidence.lifecycle.custom_runtime);
    if next.status == SandboxStatus::Rotating {
        next.lifecycle
            .home_recovery
            .clone_from(&evidence.lifecycle.home_recovery);
    }
}

fn followup_operation_id(sandbox: &Sandbox, first: &ActiveOpLease) -> String {
    first
        .effect_keys(sandbox.id.as_str())
        .supervisor_operation_key("update.admit_followup")
        .to_string()
}

fn read_image_update_intent(row: &bson::Document) -> Result<Option<ImageUpdateIntent>, ApplyError> {
    row.get("op_image_update_intent")
        .map(|value| {
            let intent: ImageUpdateIntent = bson::deserialize_from_bson(value.clone())
                .map_err(|error| corrupt(error.to_string()))?;
            if intent.request_id.is_empty()
                || intent.first_leg_id.is_empty()
                || intent.request_id == intent.first_leg_id
                || intent.first_leg_fence <= 0
                || intent.original_image == intent.target_image
                || !crate::agent_lifecycle::valid_immutable_image(&intent.original_image)
                || !crate::agent_lifecycle::valid_immutable_image(&intent.target_image)
            {
                return Err(corrupt("invalid admitted image update intent".into()));
            }
            Ok(intent)
        })
        .transpose()
}
