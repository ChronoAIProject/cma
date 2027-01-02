//! Preserve the application's aggregate effects around the Usage save protocol.

use super::*;
use crate::store::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, signed, start_transaction, unsigned,
    CommitOutcome, TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_core_store::credit_standing::CreditPreflight;
use cma_usage::{
    usage_save::{self, SavedUsageError, SavedUsageSource, UsageSaveFailure, UsageSavePort},
    usage_save_custody_rules::{usage_save_custody, usage_save_image_fence, UsageSaveWrite},
    usage_store_rules::{usage_replace_applied, usage_save_expected_revision},
};
use layer2_core::{released_runtime::ReleasedLane, sandbox::SandboxRuntimeImageOrigin};
use layer3_adapter::ReleasedRuntime;
use mongodb::error::Error;

struct ApplicationSave<'a> {
    store: &'a MongoSandboxStore,
    expected: u64,
    sandbox: &'a Sandbox,
    at: String,
    acquisition: Option<&'a Document>,
    release: Option<(&'a ReleasedRuntime, ReleasedLane)>,
    credit: Option<&'a CreditPreflight>,
}

#[async_trait::async_trait]
impl UsageSavePort for ApplicationSave<'_> {
    type DomainError = SandboxStoreError;

    // formal: blocked — Start the original MongoDB session for Usage's save disposition. | usage_save_retries_known_aborts_without_refreshing_revision_or_replaying_unknown_variant_2
    async fn open(&self) -> Result<ClientSession, Error> {
        self.store.client.start_session().await
    }

    // formal: blocked — Start the MongoDB transaction with the established flags. | usage_save_retries_known_aborts_without_refreshing_revision_or_replaying_unknown_variant_6
    async fn start(&self, session: &mut ClientSession) -> Result<(), Error> {
        start_transaction(session).await
    }

    // formal: blocked — Invoke the existing application custody effects on the same MongoDB session, keeping the exact error variant. | usage_save_retries_known_aborts_without_refreshing_revision_or_replaying_unknown_variant_8
    async fn apply(
        &self,
        session: &mut ClientSession,
    ) -> Result<(), UsageSaveFailure<Self::DomainError>> {
        apply(
            self.store,
            session,
            self.expected,
            self.sandbox,
            &self.at,
            self.acquisition,
            self.release,
            self.credit,
        )
        .await
        .map_err(|error| match error {
            TransactionEventError::Driver(error) => UsageSaveFailure::Driver(error),
            TransactionEventError::Domain(error) => UsageSaveFailure::Domain(error),
        })
    }

    // formal: blocked — Use the original MongoDB guarded abort at the proved apply-failure boundary. | usage_save_retries_known_aborts_without_refreshing_revision_or_replaying_unknown_variant_5
    async fn abort(&self, session: &mut ClientSession) {
        let _ = session.abort_guarded().await;
    }

    // formal: blocked — Supply the actual MongoDB CommitResolution directly to the proved usage_save_commit rule. | usage_save_retries_known_aborts_without_refreshing_revision_or_replaying_unknown_variant_7
    async fn commit(&self, session: &mut ClientSession) -> CommitOutcome {
        commit_transaction(session).await
    }

    // formal: blocked — Interpret the original MongoDB transaction labels for the proved retry decision. | usage_save_retries_known_aborts_without_refreshing_revision_or_replaying_unknown_variant_2
    fn transient(&self, error: &Error) -> bool {
        is_transient(error)
    }

    // formal: blocked — Preserve the duplicate-key and availability errors from the original MongoDB driver. | sandbox_usage_duplicate_metadata_save_preserves_store_error_and_ledger
    fn driver_error(&self, error: Error) -> Self::DomainError {
        unavailable(error)
    }

    // formal: no decision — Preserve the original conflict after the retry budget is exhausted.
    fn exhausted(&self) -> Self::DomainError {
        SandboxStoreError::Conflict
    }
}

// Compare the canonical runtime-update request before the credit preflight.
pub(in crate::store) fn starts_runtime_update(current: &Sandbox, next: &Sandbox) -> bool {
    let proposed = next.open_runtime_update_request();
    proposed.is_some_and(|request| request.started_at.is_none())
        && current.open_runtime_update_request() != proposed
}

// formal: blocked — Run the proved retry decisions through the original MongoDB transaction and Sandbox custody ports. | usage_save_retries_known_aborts_without_refreshing_revision_or_replaying_unknown_variant_7
pub(in crate::store) async fn save(
    store: &MongoSandboxStore,
    expected: u64,
    sandbox: &Sandbox,
    acquisition: Option<&Document>,
    release: Option<(&ReleasedRuntime, ReleasedLane)>,
) -> Result<(), SandboxStoreError> {
    save_with_credit(store, expected, sandbox, acquisition, release, None).await
}

// formal: blocked — Supply the actual credit preflight to the existing Usage save transaction. | usage_save_retries_known_aborts_without_refreshing_revision_or_replaying_unknown_variant_7
pub(in crate::store) async fn save_with_credit(
    store: &MongoSandboxStore,
    expected: u64,
    sandbox: &Sandbox,
    acquisition: Option<&Document>,
    release: Option<(&ReleasedRuntime, ReleasedLane)>,
    credit: Option<&CreditPreflight>,
) -> Result<(), SandboxStoreError> {
    usage_save::save_with_usage(
        &ApplicationSave {
            store,
            expected,
            sandbox,
            at: sandbox.updated_at.clone(),
            acquisition,
            release,
            credit,
        },
        TRANSACTION_ATTEMPTS,
    )
    .await
}

// formal: blocked — Project the actual Layer 2 image-origin discriminant into the proved usage_save_image_fence comparison. | sandbox_save_projection_preserves_an_image_only_change
fn runtime_image_origin_tag(origin: Option<SandboxRuntimeImageOrigin>) -> Option<u8> {
    origin.map(|origin| match origin {
        SandboxRuntimeImageOrigin::ManagedDesktop => 0,
        SandboxRuntimeImageOrigin::ManagedMachine => 1,
        SandboxRuntimeImageOrigin::UserSelected => 2,
    })
}

// formal: blocked — Apply the original Sandbox aggregate, custody, origin and credential ports in the MongoDB transaction before metering. | usage_save_retries_known_aborts_without_refreshing_revision_or_replaying_unknown_variant_5
async fn apply(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    expected: u64,
    sandbox: &Sandbox,
    at: &str,
    acquisition: Option<&Document>,
    release: Option<(&ReleasedRuntime, ReleasedLane)>,
    credit: Option<&CreditPreflight>,
) -> Result<(), TransactionEventError> {
    use TransactionEventError::{Domain, Driver};
    crate::store::work_publication::fence_transaction(store, session)
        .await
        .map_err(|error| match error {
            crate::store::work_publication::FenceError::Domain(error) => Domain(error),
            crate::store::work_publication::FenceError::Driver(error) => Driver(error),
        })?;
    let plan = usage_save_custody(acquisition, sandbox.work.authority_protocol.is_some());
    if plan.retain_authority_floor {
        crate::store::work_schema::floor::retain(store, session)
            .await
            .map_err(Driver)?;
    }
    let current = store
        .sandboxes
        .find_one(doc! { "_id": sandbox.id.as_str() })
        .session(&mut *session)
        .await
        .map_err(Driver)?
        .ok_or(Domain(SandboxStoreError::NotFound))?;
    let parent = crate::store::sandboxes::read_sandbox(&current).map_err(Domain)?;
    if starts_runtime_update(&parent, sandbox) {
        store
            .check_fresh_runtime_credit(session, &parent, credit)
            .await
            .map_err(Driver)?
            .map_err(Domain)?;
    }
    if usage_save_image_fence(
        runtime_image_origin_tag(parent.lifecycle.runtime_image_origin),
        runtime_image_origin_tag(sandbox.lifecycle.runtime_image_origin),
        parent.lifecycle.trigger_machine_image.as_deref(),
        sandbox.lifecycle.trigger_machine_image.as_deref(),
    ) {
        super::super::managed_machine_origin::fence(store, &parent, sandbox, session).await?;
    }
    crate::store::native_retirement_action::preserve_custody(&current, &parent, sandbox)
        .map_err(Domain)?;
    parent
        .validate_retirement_archive_successor(sandbox)
        .map_err(|_| Domain(SandboxStoreError::Conflict))?;
    if matches!(&plan.write, UsageSaveWrite::Acquisition(_)) {
        crate::store::sandbox_credentials::issuance::legacy::preserve(
            store, &parent, sandbox, session,
        )
        .await
        .map_err(Driver)?;
    }
    if let Some((release, lane)) = release {
        store
            .fence_released_admission(release, lane, session)
            .await
            .map_err(Domain)?;
    }
    let previous_revision = expected;
    let expected = signed(expected, "sandbox revision")
        .map_err(|error| Domain(SandboxStoreError::Corrupt(error)))?;
    if !usage_save_expected_revision(current.get_i64("revision").ok(), expected) {
        return Err(Domain(SandboxStoreError::Conflict));
    }
    let seq = current
        .get_i64("last_seq")
        .map_err(|error| Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let seq = unsigned(seq, "sandbox sequence")
        .map_err(|error| Domain(SandboxStoreError::Corrupt(error)))?;
    let (origin_type, launch_id, operation_id) =
        crate::store::sandboxes::sandbox_origin_fields(sandbox).map_err(Domain)?;
    let mut filter = doc! {
        "_id": sandbox.id.as_str(), "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": expected, "origin_type": origin_type, "origin_launch_id": launch_id,
        "origin_operation_id": operation_id,
        "channel_reuse_cleanup_execution": { "$exists": false },
        "channel_retirement_finalization": { "$exists": false },
    };
    if let UsageSaveWrite::Acquisition(acquisition) = &plan.write {
        // The authority predicate and metering remain in this exact write's
        // transaction. A pre-read cannot authorize delayed claim delivery.
        filter = doc! {"$and":[filter, (*acquisition).clone()]};
    }
    let filter =
        crate::store::work_publication::sandbox(filter, sandbox.id.as_str()).map_err(Domain)?;
    let mut replacement =
        crate::store::sandboxes::sandbox_replacement_fields(sandbox).map_err(Domain)?;
    if matches!(&plan.write, UsageSaveWrite::Acquisition(_)) {
        crate::store::released_runtimes::pin_first_dispatch(
            store,
            &current,
            &parent,
            &mut replacement,
        )
        .map_err(Domain)?;
    } else {
        crate::store::released_runtimes::pin_replacement_dispatch(
            store,
            &parent,
            sandbox,
            &mut replacement,
        )
        .map_err(Domain)?;
    }
    let updated = store
        .sandboxes
        .update_one(
            crate::store::work_schema::query(filter),
            if matches!(&plan.write, UsageSaveWrite::Acquisition(_)) {
                crate::store::work_lease_update::acquisition(replacement)
            } else {
                crate::store::work_lease_update::replacement(replacement)
            },
        )
        .session(&mut *session)
        .await
        .map_err(Driver)?;
    if !usage_replace_applied(updated.matched_count) {
        return Err(Domain(SandboxStoreError::Conflict));
    }
    super::record(
        store,
        session,
        sandbox,
        seq,
        at,
        (seq, previous_revision),
        crate::store::sandbox_usage::UsageObservation::Lifecycle,
    )
    .await
}

struct ApplicationSavedSource(fn(&Document) -> Result<Sandbox, SandboxStoreError>);

impl SavedUsageSource for ApplicationSavedSource {
    type Sandbox = Sandbox;
    type DecodeError = SandboxStoreError;

    // formal: blocked — Decode the persisted Sandbox with the caller's original MongoDB BSON reader. | sandbox_usage_metadata_revision_then_pause_keeps_the_entire_active_interval
    fn decode(&self, document: &Document) -> Result<Self::Sandbox, Self::DecodeError> {
        (self.0)(document)
    }

    // formal: no decision — Borrow the existing Sandbox-to-Usage observation projection.
    fn observed<'a>(&self, sandbox: &'a Self::Sandbox) -> Observation<'a> {
        Observation::from(sandbox)
    }

    // formal: no decision — Borrow the actual persisted write timestamp.
    fn updated_at<'a>(&self, sandbox: &'a Self::Sandbox) -> &'a str {
        &sandbox.updated_at
    }
}

// formal: blocked — Use the original MongoDB aggregate decoder for Usage's proved saved-parent check. | sandbox_usage_metadata_revision_then_pause_keeps_the_entire_active_interval
pub(in crate::store) async fn record_saved(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox: &Sandbox,
    expected_revision: u64,
) -> Result<(), TransactionEventError> {
    record_saved_with(
        store,
        session,
        sandbox,
        expected_revision,
        crate::store::sandboxes::read_sandbox,
    )
    .await
}

// formal: blocked — Use the original MongoDB access-grant decoder for Usage's proved saved-parent check. | mongo_hot_scope_requires_matching_restart_attachment_and_meters_settled_fence
pub(in crate::store) async fn record_saved_for_access_grant(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox: &Sandbox,
    expected_revision: u64,
) -> Result<(), TransactionEventError> {
    record_saved_with(
        store,
        session,
        sandbox,
        expected_revision,
        crate::store::agent_access_requests::grant::read_sandbox_for_access_grant,
    )
    .await
}

// formal: blocked — Keep MongoDB decode and downstream capture on the original session around Usage's saved-parent proof. | sandbox_usage_metadata_revision_then_pause_keeps_the_entire_active_interval
async fn record_saved_with(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox: &Sandbox,
    expected_revision: u64,
    read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
) -> Result<(), TransactionEventError> {
    let recorded = usage_persistence(store)
        .record_saved_usage(
            &store.sandboxes,
            session,
            &Observation::from(sandbox),
            expected_revision,
            &ApplicationSavedSource(read_sandbox),
        )
        .await
        .map_err(|error| match error {
            SavedUsageError::MissingParent => {
                TransactionEventError::Domain(SandboxStoreError::NotFound)
            }
            SavedUsageError::Decode(error) => TransactionEventError::Domain(error),
            SavedUsageError::Ledger(error) => usage_write_error(error),
        })?;
    if let Some(recorded) = recorded {
        capture_observation(
            store,
            session,
            &recorded.sandbox,
            Some((recorded.state, recorded.event)),
        )
        .await?;
    }
    Ok(())
}

// formal: blocked — Classify the original MongoDB duplicate-key failure and retain its availability text. | sandbox_usage_duplicate_metadata_save_preserves_store_error_and_ledger
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    if is_duplicate_key(&error) {
        SandboxStoreError::Duplicate
    } else {
        SandboxStoreError::Unavailable(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_save_projection_preserves_an_image_only_change() {
        use SandboxRuntimeImageOrigin::{ManagedDesktop, ManagedMachine, UserSelected};
        assert_eq!(runtime_image_origin_tag(None), None);
        assert_eq!(runtime_image_origin_tag(Some(ManagedDesktop)), Some(0));
        assert_eq!(runtime_image_origin_tag(Some(ManagedMachine)), Some(1));
        assert_eq!(runtime_image_origin_tag(Some(UserSelected)), Some(2));
        let machine = runtime_image_origin_tag(Some(ManagedMachine));
        assert!(usage_save_image_fence(
            machine,
            machine,
            Some("old-image"),
            Some("new-image")
        ));
        assert!(usage_save_image_fence(
            machine,
            runtime_image_origin_tag(Some(ManagedDesktop)),
            Some("same"),
            Some("same")
        ));
        assert!(!usage_save_image_fence(
            machine,
            machine,
            Some("same"),
            Some("same")
        ));
    }
}
