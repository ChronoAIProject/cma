//! Fresh lifecycle operations check majority control and capacity before the
//! single-document insert. Recovery never repeats this admission check.

use super::winner::WINNER_READ_LIMIT;
use super::*;
use crate::agent_lifecycle::payload_digest;
use crate::store::credit_admission_rules::{
    lifecycle_credit_parent_row, lifecycle_credit_payer, lifecycle_credit_session,
    new_credit_verdict, LifecycleCreditPayer, NewCreditRefusal,
};
use crate::store::released_runtimes::{LaneFence, MongoReleasedRuntimes};
use crate::store::sandbox_mongo as transaction;
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::warm_pools_v2::selection::SelectedPool;
use cma_core_store::credit_standing::{CreditPreflight, CreditStart};
use layer2_core::operation_keys::{sandbox_shard_id, DeterministicKeyTree};
use layer2_core::sandbox::store::SandboxStoreError;

/// A transaction statement's result. `None`: the server aborted it in favour of
/// a transaction still open, and the whole transaction may be run again.
fn settled<T>(result: mongodb::error::Result<T>) -> Result<Option<T>, StoreError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if transaction::is_transient(&error) => Ok(None),
        Err(error) => Err(driver(error)),
    }
}

type CapturedRelease<'a> = (
    &'a layer3_adapter::ReleasedRuntime,
    layer2_core::released_runtime::ReleasedLane,
);

pub(super) const CREATE_ROUTE: &str = "create_agent_lifecycle";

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
    #[error("insufficient credits")]
    CreditRestricted,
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
}

impl MongoAgentLifecycleStore {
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
        release: Option<CapturedRelease<'_>>,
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
        release: Option<CapturedRelease<'_>>,
    ) -> Result<CreateResult, LifecycleCreateError> {
        self.finish_selected_create(record, release, None).await
    }

    async fn finish_selected_create(
        &self,
        mut record: LifecycleRecord,
        release: Option<CapturedRelease<'_>>,
        selection: Option<SelectedPool>,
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
            record.capture_selected_pool(pool)?;
        }
        if self.fresh_machine_image_origin_enabled && record.admitted_machine_image().is_some() {
            record.fresh_machine_origin =
                Some(crate::store::fresh_machine_origin::Admission::Admitted);
        }
        let credit = self.lifecycle_credit_preflight(&record, &owner).await;
        let started = std::time::Instant::now();
        let mut attempt = 0;
        loop {
            match self
                .insert_admitted(&record, release, selection.as_ref(), credit.as_ref())
                .await
            {
                Ok(Some(result)) => return Ok(result),
                Ok(None) => {}
                Err(error @ LifecycleCreateError::CreditRestricted) => {
                    return self
                        .replay(&owner, &record.key, &record.input.request)
                        .await?
                        .map(|existing| CreateResult::Existing(Box::new(existing)))
                        .ok_or(error);
                }
                Err(error) => return Err(error),
            }
            if started.elapsed() >= WINNER_READ_LIMIT {
                return Err(
                    StoreError::Unavailable("lifecycle admission stayed contended".into()).into(),
                );
            }
            // The other transaction ends; the next attempt meets its outcome.
            attempt += 1;
            tokio::time::sleep(transaction::transient_retry_delay(attempt)).await;
        }
    }

    // formal: core — Preflight the exact optional parent or authorized creation owner. | store::credit_admission_rules::lifecycle_credit_payer
    async fn lifecycle_credit_preflight(
        &self,
        record: &LifecycleRecord,
        owner: &SubjectId,
    ) -> Option<CreditPreflight> {
        let store = self.credit_store.get()?;
        match lifecycle_credit_payer(record.sandbox_id.as_ref(), owner) {
            LifecycleCreditPayer::Parent(parent) => {
                store
                    .credit_preflight_for_sandbox(&layer2_core::SandboxId(parent.clone()))
                    .await
            }
            LifecycleCreditPayer::Owner(owner) => {
                store.credit_preflight(owner, CreditStart::Ordinary).await
            }
        }
        .ok()
        .flatten()
    }

    // formal: core — Preserve disabled admission and select the parent or owner from the exact record before reading the session. | store::credit_admission_rules::lifecycle_credit_session
    async fn check_lifecycle_credit(
        &self,
        session: &mut mongodb::ClientSession,
        record: &LifecycleRecord,
        credit: Option<&CreditPreflight>,
    ) -> Result<Result<(), SandboxStoreError>, mongodb::error::Error> {
        let Some((store, payer)) = lifecycle_credit_session(
            self.credit_store.get(),
            record.sandbox_id.as_ref(),
            record.owner.as_str(),
        ) else {
            return Ok(Ok(()));
        };
        match payer {
            LifecycleCreditPayer::Parent(parent) => {
                let namespace = store.sandboxes.namespace();
                let sandboxes = session
                    .client()
                    .database(&namespace.db)
                    .collection::<mongodb::bson::Document>(&namespace.coll);
                let observed = sandboxes
                    .find_one(doc! { "_id": parent })
                    .session(&mut *session)
                    .await;
                let Ok(row) = lifecycle_credit_parent_row(observed)? else {
                    return Ok(Err(SandboxStoreError::NotFound));
                };
                let parent = match crate::store::sandboxes::read_sandbox(&row) {
                    Ok(parent) => parent,
                    Err(error) => return Ok(Err(error)),
                };
                store.check_parent_credit(session, &parent, credit).await
            }
            LifecycleCreditPayer::Owner(owner) => {
                self.check_new_lifecycle_credit(session, &SubjectId::new(owner), credit)
                    .await
            }
        }
    }

    // formal: core — Use the shared admission verdict on the actual session result or disabled port. | store::credit_admission_rules::new_credit_verdict
    pub(super) async fn check_new_lifecycle_credit(
        &self,
        session: &mut mongodb::ClientSession,
        payer: &SubjectId,
        credit: Option<&CreditPreflight>,
    ) -> Result<Result<(), SandboxStoreError>, mongodb::error::Error> {
        let observed = match self.credit_store.get() {
            Some(store) => Some(store.read_credit_admission(session, payer, credit).await),
            None => None,
        };
        Ok(
            new_credit_verdict(observed)?.map_err(|refusal| match refusal {
                NewCreditRefusal::Restricted => SandboxStoreError::CreditRestricted,
                NewCreditRefusal::Unavailable => {
                    SandboxStoreError::Unavailable("owner credit standing is unavailable".into())
                }
            }),
        )
    }

    /// One attempt of the admission transaction. `None`: a statement was
    /// aborted in favour of a transaction still open, so nothing is decided.
    async fn insert_admitted(
        &self,
        record: &LifecycleRecord,
        release: Option<(&MongoReleasedRuntimes, CapturedRelease<'_>)>,
        selection: Option<&SelectedPool>,
        credit: Option<&CreditPreflight>,
    ) -> Result<Option<CreateResult>, LifecycleCreateError> {
        let (inserted, met_at) = if selection.is_some()
            || release.is_some()
            || record.creation_fence.is_some()
            || self.credit_store.get().is_some()
        {
            let database = self
                .operations
                .client()
                .database(&self.operations.namespace().db);
            let mut session = database.client().start_session().await.map_err(driver)?;
            transaction::start_transaction(&mut session)
                .await
                .map_err(driver)?;
            let decision = self
                .check_lifecycle_credit(&mut session, record, credit)
                .await;
            let decision = match settled(decision)? {
                Some(decision) => decision,
                None => return Ok(None),
            };
            if let Err(error) = decision {
                session.abort_guarded().await.map_err(driver)?;
                return Err(match error {
                    SandboxStoreError::CreditRestricted => LifecycleCreateError::CreditRestricted,
                    other => StoreError::Unavailable(other.to_string()).into(),
                });
            }
            if let Some(pool) = selection {
                let current = pool.current_in(&database, &mut session).await;
                let Some(current) = settled(current)? else {
                    return Ok(None);
                };
                if !current {
                    session.abort_guarded().await.map_err(driver)?;
                    return Err(LifecycleCreateError::StaleReleasedRuntime);
                }
            }
            if let Some((store, (snapshot, lane))) = release {
                match store.fence_snapshot(snapshot, lane, &mut session).await {
                    Ok(LaneFence::Active) => {}
                    Ok(LaneFence::Contended) => return Ok(None),
                    Ok(LaneFence::Moved) => {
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
                );
                let Some(linked) = settled(linked.await)? else {
                    return Ok(None);
                };
                if !linked {
                    session.abort_guarded().await.map_err(driver)?;
                    let winner = self.read_winner(record, session.operation_time());
                    return winner.await.map(Some);
                }
            }
            let inserted = match self
                .operations
                .insert_one(record)
                .session(&mut session)
                .await
            {
                Ok(_) => match transaction::commit_transaction(&mut session).await {
                    transaction::CommitOutcome::Committed => Ok(()),
                    transaction::CommitOutcome::Unknown(_) => {
                        let winner = self.read_winner(record, session.operation_time());
                        return winner.await.map(Some);
                    }
                    transaction::CommitOutcome::Retry(error)
                    | transaction::CommitOutcome::Failed(error) => Err(error),
                },
                Err(error) => Err(error),
            };
            // A conflicting insert has seen the winner no later than this time.
            (inserted, session.operation_time())
        } else {
            let inserted = self.operations.insert_one(record).await.map(|_| ());
            (inserted, None)
        };
        match inserted {
            Ok(_) => Ok(Some(CreateResult::Created(record.id.clone()))),
            Err(error)
                if is_duplicate_key(&error)
                    || error.contains_label("UnknownTransactionCommitResult") =>
            {
                self.read_winner(record, met_at).await.map(Some)
            }
            Err(error) if transaction::is_transient(&error) => Ok(None),
            Err(error) => Err(driver(error).into()),
        }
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
