//! Fresh lifecycle operations check majority control and capacity before the
//! single-document insert. Recovery never repeats this admission check.

use super::*;
use crate::agent_lifecycle::payload_digest;
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::operation_keys::{sandbox_shard_id, DeterministicKeyTree};
use layer2_core::sandbox::store::SandboxStoreError;

const CREATE_ROUTE: &str = "create_agent_lifecycle";

pub(super) async fn ensure_scope_index(
    operations: &Collection<LifecycleRecord>,
) -> Result<(), StoreError> {
    crate::store::schema::startup_indexes(
        operations,
        [IndexModel::builder()
            .keys(doc! { "ingress_scope": 1 })
            .options(
                IndexOptions::builder()
                    .unique(true)
                    .partial_filter_expression(doc! { "ingress_scope": { "$exists": true } })
                    .build(),
            )
            .build()],
    )
    .await
    .map_err(driver)?;
    Ok(())
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum LifecycleCreateError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("new work is temporarily paused; existing work continues")]
    AdmissionPaused,
    #[error("retained home capacity is temporarily unavailable")]
    HomeCapacity,
    #[error("released runtime changed before lifecycle admission")]
    StaleReleasedRuntime,
}

impl LifecycleRecord {
    pub(super) fn for_admission(
        id: String,
        owner: &SubjectId,
        key: &str,
        ingress_scope: String,
        input: LifecycleInput,
    ) -> Result<Self, StoreError> {
        let payload_sha256 = payload_digest(&input.request)?;
        let now = DateTime::now();
        let shard_id = sandbox_shard_id(&id);
        Ok(Self {
            id,
            owner: owner.to_string(),
            key: key.to_owned(),
            ingress_scope: Some(ingress_scope),
            payload_sha256: Some(payload_sha256),
            terminal_receipt: None,
            creation_wire: None,
            creation_fence: None,
            input,
            released_lane: None,
            canary_admission: None,
            fresh_machine_origin: None,
            canary_manifest_digest: None,
            canary_redemption_key: None,
            status: "queued".into(),
            phase: "queued".into(),
            events: Vec::new(),
            sandbox_id: None,
            shard_id: Some(shard_id),
            agent_id: None,
            repository_commit: None,
            repository_access_pin: None,
            public_repository: None,
            error: None,
            failure: None,
            connection: None,
            lease_expires_at: None,
            op_lease: Some(doc! { "op_fence": 0_i64 }),
            lease_token: None,
            attempts: 0,
            sandbox_quota_refusals: None,
            retry_at: None,
            created_at: now,
            updated_at: now,
            document_schema_version: DOCUMENT_SCHEMA_VERSION,
        })
    }

    pub(crate) fn terminal_receipt(&self) -> Result<Option<(u16, Vec<u8>)>, StoreError> {
        use super::super::creation_outcomes::TerminalReceipt;

        let receipt = match self.status.as_str() {
            "succeeded" | "failed" => match &self.terminal_receipt {
                Some(receipt) => receipt.clone(),
                // Pre-cutover operations have final outcome fields but no byte snapshot.
                None => TerminalReceipt::from_outcome(
                    &self.id,
                    self.agent_id.as_deref(),
                    self.error.as_deref(),
                    self.failure.as_ref(),
                    None,
                )?,
            },
            _ => return Ok(None),
        };
        receipt.into_parts().map(Some)
    }

    /// The release selected by the ordinary creation of a new Machine Sandbox.
    pub(in crate::store) fn admitted_machine_image(&self) -> Option<&str> {
        let request = &self.input.request;
        if self.document_schema_version != DOCUMENT_SCHEMA_VERSION
            || self.canary_admission.is_some()
            || canary_key::is_reserved(&self.key)
            || !self.input.behavior.uses_repository_profile()
            || !request.machine_included
            || request.image.is_some()
            || request.workspace_id.is_some()
            || request.sandbox_id.is_some()
        {
            return None;
        }
        self.input
            .resolved_image
            .as_deref()
            .filter(|image| crate::agent_lifecycle::valid_immutable_image(image))
    }
}

impl MongoAgentLifecycleStore {
    pub(super) async fn lookup_ingress(
        &self,
        owner: &SubjectId,
        key: &str,
        request: &AgentLifecycleCreateRequest,
    ) -> Result<Option<LifecycleRecord>, StoreError> {
        let scope = DeterministicKeyTree::ingress_scope_key(owner.as_str(), CREATE_ROUTE, key);
        let record = self
            .operations
            .find_one(doc! {
                "owner": owner.as_str(),
                "$or": [
                    { "ingress_scope": scope },
                    { "ingress_scope": { "$exists": false }, "key": key },
                ],
            })
            .await
            .map_err(driver)?;
        if let Some(record) = &record {
            schema::require_current(record.document_schema_version)?;
            let saved = match &record.payload_sha256 {
                Some(digest) => digest.clone(),
                None => payload_digest(&record.input.request)?,
            };
            if saved != payload_digest(request)? {
                return Err(StoreError::RevisionConflict {
                    expected: 0,
                    actual: 1,
                });
            }
        }
        Ok(record)
    }

    #[cfg(test)]
    pub(crate) async fn create(
        &self,
        owner: &SubjectId,
        key: &str,
        input: LifecycleInput,
    ) -> Result<CreateResult, LifecycleCreateError> {
        self.create_with_submission(owner, key, input, None, None)
            .await
    }

    pub(crate) fn creation_terminal_settlement_enabled(&self) -> bool {
        self.creation_terminal_settlement_enabled
    }

    pub(crate) fn supports_creation(
        &self,
        fence: &layer2_core::sandbox::store::CreationFence,
    ) -> bool {
        self.creation_writer_epoch.as_deref() == Some(fence.epoch.as_str())
    }

    pub(crate) async fn create_with_submission(
        &self,
        owner: &SubjectId,
        key: &str,
        input: impl Into<LifecycleAdmission>,
        submission: Option<layer1_public::rest::creation_outcomes::Submission>,
        release: Option<(
            &layer3_adapter::ReleasedRuntime,
            layer2_core::released_runtime::ReleasedLane,
        )>,
    ) -> Result<CreateResult, LifecycleCreateError> {
        use layer1_public::rest::creation_outcomes::is_covered_key;

        let LifecycleAdmission {
            input,
            parent,
            selection,
        } = input.into();
        if canary_key::is_reserved(key) {
            return Err(StoreError::Malformed("reserved lifecycle key".into()).into());
        }
        let (creation_wire, creation_fence) = match submission {
            Some(submission) => (
                Some(CreationWire {
                    deployment: submission.deployment,
                    digest: submission.wire_digest,
                }),
                submission.fence,
            ),
            None => (None, None),
        };
        if is_covered_key(key) != creation_fence.is_some() {
            return Err(StoreError::Malformed(
                "creation submission fence missing or unsupported".into(),
            )
            .into());
        }
        if let Some(existing) = self.lookup_ingress(owner, key, &input.request).await? {
            return Ok(CreateResult::Existing(Box::new(existing)));
        }
        let scope = DeterministicKeyTree::ingress_scope_key(owner.as_str(), CREATE_ROUTE, key);
        // Covered proofs retain their fixed 32-character operation ID format.
        let id = scope[..32].to_owned();
        let mut record = LifecycleRecord::for_admission(id, owner, key, scope, input)?;
        if let Some(parent) = parent {
            record.shard_id = Some(sandbox_shard_id(parent.as_str()));
            record.sandbox_id = Some(parent.to_string());
        }
        record.creation_wire = creation_wire;
        record.creation_fence = creation_fence;
        self.finish_selected_create(record, release, selection)
            .await
    }

    #[cfg(test)]
    pub(super) async fn finish_create(
        &self,
        record: LifecycleRecord,
        release: Option<(
            &layer3_adapter::ReleasedRuntime,
            layer2_core::released_runtime::ReleasedLane,
        )>,
    ) -> Result<CreateResult, LifecycleCreateError> {
        self.finish_selected_create(record, release, None).await
    }

    async fn finish_selected_create(
        &self,
        mut record: LifecycleRecord,
        release: Option<(
            &layer3_adapter::ReleasedRuntime,
            layer2_core::released_runtime::ReleasedLane,
        )>,
        selection: Option<crate::store::warm_pools_v2::selection::SelectedPool>,
    ) -> Result<CreateResult, LifecycleCreateError> {
        let owner = SubjectId::new(&record.owner);
        let request = &record.input.request;
        let new_home = (request.sandbox_id.is_none() && request.workspace_id.is_none())
            .then_some((&owner, self.global_sandbox_limit));
        match super::super::admission_checks::require_fresh_lifecycle(
            &self.admission_settings,
            new_home,
        )
        .await
        {
            Ok(()) => {}
            Err(
                error @ (SandboxStoreError::AdmissionPaused
                | SandboxStoreError::GlobalCapacityReached),
            ) => {
                let refusal = if error == SandboxStoreError::AdmissionPaused {
                    LifecycleCreateError::AdmissionPaused
                } else {
                    LifecycleCreateError::HomeCapacity
                };
                // A concurrent exact writer may have committed after the outer replay read.
                return self
                    .replay(&owner, &record.key, request)
                    .await?
                    .map(|existing| CreateResult::Existing(Box::new(existing)))
                    .ok_or(refusal);
            }
            Err(error) => return Err(StoreError::Unavailable(error.to_string()).into()),
        }
        if record
            .creation_fence
            .as_ref()
            .is_some_and(|fence| !self.supports_creation(fence))
        {
            return Err(
                StoreError::Unavailable("creation submission epoch is unsupported".into()).into(),
            );
        }
        let release = self.released_lanes.as_ref().zip(release);
        if let Some((_, (snapshot, lane))) = release {
            let image = match lane {
                layer2_core::released_runtime::ReleasedLane::Agent => Some(snapshot.agent.as_str()),
                layer2_core::released_runtime::ReleasedLane::Machine => snapshot.machine.as_deref(),
            };
            if released::managed_lifecycle_release_lane(
                &record.input.request,
                record.input.behavior,
            ) != Some(lane)
                || image.is_none()
                || record.input.resolved_image.as_deref() != image
            {
                return Err(StoreError::Malformed(
                    "lifecycle image differs from its released runtime admission".into(),
                )
                .into());
            }
            record.released_lane = Some(lane);
        }

        if let Some(pool) = &selection {
            if record.input.capacity != Some(pool.capacity)
                || record.input.resolved_image.as_deref() != Some(pool.image.as_str())
                || record.input.request.image.is_some()
                || record.input.request.sandbox_id.is_some()
                || record.input.request.workspace_id.is_some()
                || record.input.request.machine_included != pool.lane.is_machine()
            {
                return Err(StoreError::Malformed(
                    "lifecycle input differs from the selected pool".into(),
                )
                .into());
            }
            record.released_lane = Some(if pool.lane.is_machine() {
                layer2_core::released_runtime::ReleasedLane::Machine
            } else {
                layer2_core::released_runtime::ReleasedLane::Agent
            });
        }
        if self.fresh_machine_image_origin_enabled && record.admitted_machine_image().is_some() {
            record.fresh_machine_origin =
                Some(crate::store::fresh_machine_origin::Admission::Admitted);
        }
        let inserted =
            if selection.is_some() || release.is_some() || record.creation_fence.is_some() {
                use crate::store::sandbox_mongo as transaction;

                let database = self
                    .operations
                    .client()
                    .database(&self.operations.namespace().db);
                let mut session = database.client().start_session().await.map_err(driver)?;
                transaction::start_transaction(&mut session)
                    .await
                    .map_err(driver)?;
                if let Some(pool) = &selection {
                    if !pool
                        .current_in(&database, &mut session)
                        .await
                        .map_err(driver)?
                    {
                        session.abort_guarded().await.map_err(driver)?;
                        return Err(LifecycleCreateError::StaleReleasedRuntime);
                    }
                }
                if let Some((store, (snapshot, lane))) = release {
                    match store.fence_snapshot(snapshot, lane, &mut session).await {
                        Ok(()) => {}
                        Err(SandboxStoreError::Conflict) => {
                            return Err(LifecycleCreateError::StaleReleasedRuntime);
                        }
                        Err(error) => return Err(StoreError::Unavailable(error.to_string()).into()),
                    }
                }
                if let Some(fence) = &record.creation_fence {
                    let linked = super::super::creation_outcomes::link_operation(
                        &database,
                        &record.owner,
                        fence,
                        &record.id,
                        &mut session,
                    )
                    .await
                    .map_err(driver)?;
                    if !linked {
                        session.abort_guarded().await.map_err(driver)?;
                        return self.read_winner(&record).await;
                    }
                }
                match self
                    .operations
                    .insert_one(&record)
                    .session(&mut session)
                    .await
                {
                    Ok(_) => match transaction::commit_transaction(&mut session).await {
                        transaction::CommitOutcome::Committed => Ok(()),
                        transaction::CommitOutcome::Unknown(_) => {
                            return self.read_winner(&record).await
                        }
                        transaction::CommitOutcome::Retry(error)
                        | transaction::CommitOutcome::Failed(error) => Err(error),
                    },
                    Err(error) => Err(error),
                }
            } else {
                self.operations.insert_one(&record).await.map(|_| ())
            };
        match inserted {
            Ok(_) => Ok(CreateResult::Created(record.id)),
            Err(error)
                if is_duplicate_key(&error)
                    || error.contains_label("UnknownTransactionCommitResult") =>
            {
                self.read_winner(&record).await
            }
            Err(error)
                if (selection.is_some() || release.is_some())
                    && error.contains_label("TransientTransactionError") =>
            {
                Err(LifecycleCreateError::StaleReleasedRuntime)
            }
            Err(error) => Err(driver(error).into()),
        }
    }

    async fn read_winner(
        &self,
        record: &LifecycleRecord,
    ) -> Result<CreateResult, LifecycleCreateError> {
        self.lookup_ingress(
            &SubjectId::new(&record.owner),
            &record.key,
            &record.input.request,
        )
        .await?
        .map(|existing| CreateResult::Existing(Box::new(existing)))
        .ok_or_else(|| {
            StoreError::Unavailable("lifecycle operation is not majority visible".into()).into()
        })
    }

    pub(crate) async fn fail_fenced_creation(
        &self,
        owner: &SubjectId,
        lease: &LifecycleLease,
        fence: &layer2_core::sandbox::store::CreationFence,
        message: &str,
        failure: Option<layer1_public::rest::AgentLifecycleFailure>,
        code: layer1_public::rest::creation_outcomes::RefusalCode,
    ) -> Result<bool, StoreError> {
        if !self.supports_creation(fence) {
            return Err(StoreError::Unavailable(
                "creation submission epoch is unsupported".into(),
            ));
        }
        let database = self
            .operations
            .client()
            .database(&self.operations.namespace().db);
        super::super::creation_outcomes::refuse_with_operation(
            &database,
            owner,
            fence,
            &lease.id,
            &lease.token,
            super::super::creation_outcomes::failure_update(&lease.id, message, failure, code)?,
            code,
        )
        .await
    }

    pub(crate) async fn cancel_fenced_creation(
        &self,
        owner: &SubjectId,
        record: &LifecycleRecord,
    ) -> Result<bool, StoreError> {
        let Some(fence) = record.creation_fence.as_ref() else {
            return Ok(false);
        };
        if !self.creation_terminal_settlement_enabled
            || !self.supports_creation(fence)
            || record.owner != owner.as_str()
        {
            return Ok(false);
        }
        let database = self
            .operations
            .client()
            .database(&self.operations.namespace().db);
        let mut failure = super::super::creation_outcomes::failure_update(
            &record.id,
            "Creation cancelled before Sandbox allocation",
            None,
            layer1_public::rest::creation_outcomes::RefusalCode::CreationCancelled,
        )?;
        failure
            .get_document_mut("$set")
            .expect("failure update is a set")
            .insert("connection", Bson::Null);
        let result = super::super::creation_outcomes::cancel_with_operation(
            &database, owner, fence, &record.id, failure,
        )
        .await;
        if super::super::creation_outcomes::cancellation_committed(
            &database, owner, fence, &record.id,
        )
        .await?
        {
            return Ok(true);
        }
        result.map(|_| false)
    }
}

/// Shared discovery boundary; future retries and live leases are not due work.
pub(in crate::store) fn pending_filter(now: DateTime) -> mongodb::bson::Document {
    doc! {
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "$or": [
            { "status": "queued", "$or": [
                { "retry_at": Bson::Null },
                { "retry_at": { "$lte": now } },
            ] },
            { "status": { "$in": ["running", "ready"] }, "$or": [
                { "lease_expires_at": { "$exists": false } },
                { "lease_expires_at": Bson::Null },
                { "lease_expires_at": { "$lte": now } },
            ] },
        ],
    }
}
