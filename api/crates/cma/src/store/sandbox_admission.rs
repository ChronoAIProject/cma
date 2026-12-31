//! Serialized Mongo admission for sandbox limits and live names.

use std::time::Duration;

use cma_core_store::sandbox_storage::admission_attempts::{
    AdmissionParts, AdmissionReceipt, AdmissionRows, HitProof, PreparedHit,
};
use cma_core_store::sandbox_storage::admission_replay::rules::{
    admission_insert_failure, admission_settings_failure, AdmissionSettingsFailure,
};
use cma_core_store::sandbox_storage::admission_replay::AdmissionReplayError;
use layer2_core::ids::SubjectId;
use layer2_core::sandbox::store::{
    SandboxAdmission, SandboxAdmissionReplay, SandboxAdmissionResult, SandboxAdmissionStore,
    SandboxLimitClass, SandboxStoreError,
};
use layer2_core::sandbox::{Sandbox, SandboxEvent, SandboxEventKind, SandboxOrigin};
use mongodb::bson::{doc, Bson, DateTime};

use super::native_prepared::{PreparedCommit, PreparedConsumption};
use super::outbox_debts::{DebtWriter, WriterError};
use super::sandbox_events::event_document;
use super::sandbox_mongo::{is_duplicate_key, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};
use super::sandbox_transactions::ApplyError as CreateApplyError;
use super::sandboxes::admitted_sandbox_document;
use atomic_create::{create_admission_context, insert_create_with_guard};

#[path = "sandbox_transactions/atomic_create.rs"]
pub(in crate::store) mod atomic_create;
mod canary;
mod catalogue;
mod global;
mod owner_quota;
mod public_owner;
pub(super) use cma_core_store::sandbox_storage::admission_replay::origin_filter;
mod runtime_image_origin;
mod trigger_machine;

pub(super) type AdmissionError =
    cma_core_store::sandbox_storage::admission_attempts::AdmissionError<
        super::native_prepared::ReadyProofRequest,
    >;

impl From<super::agent_conversation_store::ApplyError> for AdmissionError {
    fn from(error: super::agent_conversation_store::ApplyError) -> Self {
        match error {
            super::agent_conversation_store::ApplyError::Domain(error) => Self::Domain(error),
            super::agent_conversation_store::ApplyError::Driver(error) => Self::Driver(error),
        }
    }
}

#[async_trait::async_trait]
impl SandboxAdmissionStore for MongoSandboxStore {
    async fn sandbox_admission_replay(
        &self,
        owner: &SubjectId,
        origin: &SandboxOrigin,
    ) -> Result<Option<SandboxAdmissionReplay>, SandboxStoreError> {
        self.core()
            .read_sandbox_admission_origin(
                owner,
                origin,
                super::work_schema::query,
                super::sandboxes::read_sandbox_admission_replay,
            )
            .await
    }

    async fn admit_sandbox(
        &self,
        admission: SandboxAdmission,
    ) -> Result<SandboxAdmissionResult, SandboxStoreError> {
        let result = self.commit_sandbox_admission(admission).await?;
        // Includes durable replays and positively reconciled ambiguous commits.
        // A failed or cancelled admission leaves periodic discovery to recover.
        let sandbox_id = match &result {
            SandboxAdmissionResult::Created(s) | SandboxAdmissionResult::Existing(s) => &s.id,
        };
        self.notify_sandbox_admitted(sandbox_id);
        Ok(result)
    }

    async fn admit_catalogue_sandbox(
        &self,
        admission: SandboxAdmission,
    ) -> Result<SandboxAdmissionResult, SandboxStoreError> {
        let result = self.commit_catalogue_sandbox_admission(admission).await?;
        let sandbox_id = match &result {
            SandboxAdmissionResult::Created(s) | SandboxAdmissionResult::Existing(s) => &s.id,
        };
        self.notify_sandbox_admitted(sandbox_id);
        Ok(result)
    }
}

/// What an attempt needs besides the admission itself.
struct AdmissionSource<'a, F> {
    store: &'a MongoSandboxStore,
    observe: F,
    catalogue: bool,
}

const ADMISSION_ROWS: AdmissionRows = AdmissionRows {
    replay: super::sandboxes::read_sandbox_admission_replay,
    sandbox: super::sandboxes::read_sandbox,
};

impl MongoSandboxStore {
    async fn commit_sandbox_admission(
        &self,
        admission: SandboxAdmission,
    ) -> Result<SandboxAdmissionResult, SandboxStoreError> {
        self.commit_sandbox_admission_observing(admission, layer2_core::now_rfc3339)
            .await
    }

    // The explicit observation clock keeps the immutable admission event separate
    // from live lease/health decisions, including deterministic persistence tests.
    pub(in crate::store) async fn commit_sandbox_admission_observing<F>(
        &self,
        admission: SandboxAdmission,
        observe: F,
    ) -> Result<SandboxAdmissionResult, SandboxStoreError>
    where
        F: Fn() -> String + Send + Sync,
    {
        self.commit_sandbox_admission_inner(admission, observe, false)
            .await
    }

    async fn commit_catalogue_sandbox_admission(
        &self,
        admission: SandboxAdmission,
    ) -> Result<SandboxAdmissionResult, SandboxStoreError> {
        self.commit_sandbox_admission_inner(admission, layer2_core::now_rfc3339, true)
            .await
    }

    async fn commit_sandbox_admission_inner<F>(
        &self,
        admission: SandboxAdmission,
        observe: F,
        catalogue: bool,
    ) -> Result<SandboxAdmissionResult, SandboxStoreError>
    where
        F: Fn() -> String + Send + Sync,
    {
        let source = AdmissionSource {
            store: self,
            observe,
            catalogue,
        };
        let parts = AdmissionParts {
            store: &source,
            // Keep the transaction future out of the retry and request poll frames.
            apply: |source, admission, session, attempt| {
                Box::pin(apply(
                    source.store,
                    admission,
                    session,
                    &source.observe,
                    attempt.wait_for_prepared_lease,
                    attempt.retrying,
                    source.catalogue,
                ))
            },
            request_health: |source, due| source.store.request_prepared_ready_health(due),
            prepared_hit: |source, hit| {
                let consumption = prepared_consumption(hit);
                source.store.prepared_consumptions.committed(consumption);
            },
            rows: ADMISSION_ROWS,
        };
        self.core()
            .commit_sandbox_admission(&admission, &parts)
            .await
    }
}

/// A committed prepared hit, as the PreparedBuffer worker of its lane takes it.
fn prepared_consumption(hit: PreparedHit) -> PreparedConsumption {
    PreparedConsumption {
        operation_id: hit.operation_id,
        reservation_id: hit.reservation_id,
        sandbox_id: hit.sandbox_id,
        lane: hit.lane,
        commit: match hit.proof {
            HitProof::Confirmed => PreparedCommit::Confirmed,
            HitProof::Reconciled => PreparedCommit::Reconciled,
        },
    }
}

#[cfg(test)]
fn admission_retry_delay(attempt: usize) -> Duration {
    Duration::from_millis(
        cma_core_store::sandbox_storage::admission_replay::rules::sandbox_admission_retry_ms(
            attempt, 0,
        ),
    )
}

async fn apply<F>(
    store: &MongoSandboxStore,
    admission: &SandboxAdmission,
    session: &mut mongodb::ClientSession,
    observe: &F,
    wait_for_prepared_lease: bool,
    retrying: bool,
    catalogue: bool,
) -> Result<AdmissionReceipt, AdmissionError>
where
    F: Fn() -> String + Sync,
{
    if let Some(fence) = &admission.creation_fence {
        if store.creation_writer_epoch.as_deref() != Some(fence.epoch.as_str()) {
            return Err(AdmissionError::Domain(SandboxStoreError::Unavailable(
                "Sandbox creation epoch is unsupported".into(),
            )));
        }
    }
    let resource_policy = store
        .bindings
        .admit_sandbox(admission, session)
        .await
        .map_err(AdmissionError::Domain)?;
    let owner = admission.sandbox.owner.as_str();
    let fence = store
        .sandbox_admissions
        .find_one_and_update(
            doc! { "_id": owner },
            doc! {
                "$inc": { "fence": 1_i64 },
                "$setOnInsert": { "document_schema_version": DOCUMENT_SCHEMA_VERSION },
            },
        )
        .projection(doc! { "owner_quota": 1 })
        .upsert(true)
        .session(&mut *session)
        .await
        .map_err(|error| {
            if is_duplicate_key(&error) {
                AdmissionError::Retry(error)
            } else {
                AdmissionError::Driver(error)
            }
        })?;
    let database = store.client.database(&store.sandboxes.namespace().db);
    if let Some(sandbox) = store
        .core()
        .replay_sandbox_admission_in(
            admission,
            session,
            super::work_schema::query,
            super::sandboxes::read_sandbox_admission_replay,
        )
        .await
        .map_err(|error| match error {
            AdmissionReplayError::Domain(error) => AdmissionError::Domain(error),
            AdmissionReplayError::Driver(error) => AdmissionError::Driver(error),
        })?
    {
        return Ok(AdmissionReceipt::Existing(sandbox));
    }
    if let (SandboxOrigin::Lifecycle { operation_id }, Some(token)) =
        (&admission.sandbox.origin, admission.lifecycle_lease())
    {
        if !super::agent_lifecycle_operations::seal_child_admission(
            &database,
            owner,
            operation_id,
            token,
            session,
        )
        .await
        .map_err(AdmissionError::Driver)?
        {
            return Err(AdmissionError::Domain(
                SandboxStoreError::SandboxOriginConflict,
            ));
        }
    }
    if super::account_deletions::erasing_in_session(&database, &admission.sandbox.owner, session)
        .await
        .map_err(AdmissionError::Driver)?
    {
        return Err(AdmissionError::Domain(
            SandboxStoreError::AccountDeletionInProgress,
        ));
    }
    let image_admission = canary::verify(
        &database,
        admission,
        store.runtime_image_origin_enabled,
        session,
    )
    .await?;
    let trigger_machine =
        catalogue && catalogue::admit(&database, &admission.sandbox, session).await?;
    if retrying
        && admission.admission_cause() == layer2_core::admission::AdmissionCause::Fresh
        && super::launch_home_capacity::precheck_fresh_home(
            &store.budget_settings,
            &store.sandbox_admissions,
            &store.sandboxes,
            store.global_sandbox_limit,
            &admission.sandbox.owner,
            session,
        )
        .await
        .map_err(AdmissionError::Driver)?
        .is_some()
    {
        return Err(AdmissionError::Domain(
            SandboxStoreError::GlobalCapacityReached,
        ));
    }
    let protected = super::settings_barrier::read_or_bootstrap(
        &store.budget_settings,
        store.initial_settings,
        session,
    )
    .await
    .map_err(settings_barrier_error)?;
    let mut live_limit = admission.live_limit.min(
        admission
            .limit_class
            .current_limit(protected.settings())
            .map_err(AdmissionError::Domain)?,
    );
    if admission.limit_class == SandboxLimitClass::Owner {
        live_limit = owner_quota::fenced_quota(fence.as_ref())?.effective_limit(
            live_limit,
            store
                .public_owner_sandbox_limit(&admission.sandbox.owner, Some(&mut *session))
                .await
                .map_err(AdmissionError::Driver)?,
        );
    }
    store
        .outbox_debts()
        .offset_quota_release(session, &admission.sandbox.owner)
        .await
        .map_err(|error| match error {
            WriterError::Mongo(error) => AdmissionError::Driver(error),
            WriterError::StaleFence | WriterError::Superseded => {
                AdmissionError::Domain(SandboxStoreError::Conflict)
            }
            error => AdmissionError::Domain(SandboxStoreError::Corrupt(error.to_string())),
        })?;
    let live = store
        .sandboxes
        .count_documents(super::sandboxes::capacity::charged_owner_slots(owner))
        .session(&mut *session)
        .await
        .map_err(AdmissionError::Driver)?;
    if live >= u64::from(live_limit) {
        let usage = super::sandboxes::capacity::quota_usage(store, owner, session)
            .await
            .map_err(AdmissionError::Driver)?;
        return Err(AdmissionError::Domain(SandboxStoreError::LimitReached {
            limit: live_limit,
            live: u16::try_from(live).unwrap_or(u16::MAX),
            usage,
        }));
    }
    super::sandboxes::capacity::enforce_owner_physical_limit(store, owner, live_limit, session)
        .await?;
    let ceilings = super::budget::require_open_protected(
        &store.budget_settings,
        &store.model_budget,
        &protected,
        super::budget::now_seconds(),
        admission.admission_cause(),
        store.platform_counter_shards,
        session,
    )
    .await?;
    global::admit(store, admission, &ceilings, session).await?;
    let mut sandbox = admission.sandbox.clone();
    image_admission
        .record_origin(store, &mut sandbox, session)
        .await?;
    if trigger_machine {
        trigger_machine::admit(store, &database, &mut sandbox, session).await?;
    }
    sandbox.name = store
        .core()
        .choose_sandbox_name(session, owner, &admission.name)
        .await
        .map_err(AdmissionError::Driver)?
        .ok_or(AdmissionError::Domain(SandboxStoreError::Duplicate))?;
    let (prepared_outcome, warm_receiver_fence) =
        if let canary::ImageAdmission::Canary(lease) = image_admission {
            canary::bind(&database, &lease, &sandbox.id, session).await?;
            ("miss_runtime_canary_cold_only", None)
        } else if admission.binding.is_none() {
            use super::native_prepared::ClaimOutcome;
            // The transaction snapshot already exists. Observe now, so a health
            // completion visible in this snapshot cannot postdate our lease clock.
            let observed_at = observe();
            match super::native_prepared::claim_ready(store, &mut sandbox, &observed_at, session)
                .await?
            {
                ClaimOutcome::Claimed {
                    warm_receiver_fence,
                } => ("hit", Some(warm_receiver_fence)),
                ClaimOutcome::Busy if wait_for_prepared_lease => {
                    return Err(AdmissionError::PreparedLeaseBusy(None));
                }
                ClaimOutcome::Busy => ("miss_health_lease_timeout", None),
                ClaimOutcome::NeedsHealth(expected) if wait_for_prepared_lease => {
                    return Err(AdmissionError::PreparedLeaseBusy(Some(expected)));
                }
                ClaimOutcome::NeedsHealth(_) => ("miss_stale_ready_proof", None),
                ClaimOutcome::Miss(reason) => (reason, None),
            }
        } else {
            ("miss_bound_creation", None)
        };
    if let Some(lease) = admission
        .lifecycle_lease()
        .filter(|_| store.fresh_machine_image_origin_enabled)
    {
        crate::store::fresh_machine_origin::bind(&database, &sandbox, lease, session)
            .await
            .map_err(|error| match error {
                super::sandbox_events::TransactionEventError::Domain(error) => {
                    AdmissionError::Domain(error)
                }
                super::sandbox_events::TransactionEventError::Driver(error) => {
                    AdmissionError::Driver(error)
                }
            })?;
    }
    let event = SandboxEvent {
        sandbox_id: sandbox.id.clone(),
        seq: 1,
        appended_at: admission.event_at.clone(),
        kind: SandboxEventKind::Created,
    };
    let mut parent = admitted_sandbox_document(
        &sandbox,
        1,
        &admission.name,
        &admission.admission_fingerprint,
    )
    .map_err(AdmissionError::Domain)?;
    let admitted_at = DateTime::now();
    let ctx = create_admission_context(
        store,
        &sandbox,
        prepared_outcome == "hit",
        warm_receiver_fence,
        admitted_at,
    )
    .map_err(AdmissionError::Domain)?;
    if prepared_outcome != "hit" {
        store
            .pin_cold_create_workspace(
                session,
                admission,
                &ctx,
                &protected.settings().defaults.workspace_profile,
                &mut parent,
            )
            .await?;
    }
    insert_create_with_guard(
        store,
        session,
        &sandbox,
        &ctx,
        parent,
        warm_receiver_fence,
        admitted_at.timestamp_millis(),
    )
    .await
    .map_err(|error| match error {
        CreateApplyError::Driver(error) => classify_insert(error),
        CreateApplyError::Domain(error) => AdmissionError::Domain(error),
    })?;
    sandbox.hydrate_operation_lease(Some(ctx.lease.clone()));
    store
        .sandbox_events
        .insert_one(event_document(&event).map_err(AdmissionError::Domain)?)
        .session(&mut *session)
        .await
        .map_err(classify_insert)?;
    super::resource_access::insert_admission_policy(store, resource_policy.as_ref(), session)
        .await?;
    super::sandbox_usage::lifecycle_event(store, session, &event, None)
        .await
        .map_err(|error| match error {
            super::sandbox_events::TransactionEventError::Domain(error) => {
                AdmissionError::Domain(error)
            }
            super::sandbox_events::TransactionEventError::Driver(error) => {
                AdmissionError::Driver(error)
            }
        })?;
    if !super::creation_outcomes::publish_sandbox(
        &database,
        admission,
        sandbox.id.as_str(),
        session,
    )
    .await
    .map_err(AdmissionError::Driver)?
    {
        return Err(AdmissionError::Domain(SandboxStoreError::Unavailable(
            "Sandbox creation evidence fence is no longer held".into(),
        )));
    }
    if prepared_outcome == "hit" {
        store
            .stage_prepared_create_children(
                &sandbox,
                &ctx,
                warm_receiver_fence,
                &admission.event_at,
                session,
            )
            .await?;
    }
    // Take the shared settings fence at the tail of the transaction so early
    // refusals never contend on `platform_settings` and successful admissions
    // hold the singleton lock only across commit.
    super::settings_barrier::increment(&store.budget_settings, "admission_policy_fence", session)
        .await
        .map_err(settings_barrier_error)?;
    Ok(AdmissionReceipt::Created {
        sandbox,
        event,
        prepared_outcome,
    })
}

fn settings_barrier_error(error: super::settings_barrier::Error) -> AdmissionError {
    let driver = match error {
        super::settings_barrier::Error::Driver(error) => Some(error),
        super::settings_barrier::Error::Unreadable => None,
    };
    match admission_settings_failure(driver, is_duplicate_key) {
        AdmissionSettingsFailure::Retry(error) => AdmissionError::Retry(error),
        AdmissionSettingsFailure::Driver(error) => AdmissionError::Driver(error),
        AdmissionSettingsFailure::Unreadable => AdmissionError::Domain(SandboxStoreError::Budget(
            layer2_core::budget::BudgetError::Unavailable,
        )),
    }
}

fn classify_insert(error: mongodb::error::Error) -> AdmissionError {
    match admission_insert_failure(error, is_duplicate_key) {
        Ok(()) => AdmissionError::Duplicate,
        Err(error) => AdmissionError::Driver(error),
    }
}

#[cfg(test)]
mod commit_readback_tests;
#[cfg(test)]
#[path = "sandbox_admission_tests.rs"]
mod tests;

#[cfg(test)]
fn unique_origin_replay(
    documents: Vec<mongodb::bson::Document>,
) -> Result<Option<SandboxAdmissionReplay>, SandboxStoreError> {
    cma_core_store::sandbox_storage::admission_replay::unique_origin_replay(
        documents,
        super::sandboxes::read_sandbox_admission_replay,
    )
}
