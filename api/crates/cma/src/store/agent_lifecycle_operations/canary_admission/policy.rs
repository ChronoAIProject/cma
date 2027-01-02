//! The policy and owner grant slots share the existing authority namespaces.

use super::*;
use crate::store::account_deletions;
use cma_pools::canary_grant::{
    canary_grant_matches, canary_revision_successor, CanaryGrantIdentity, CanaryGrantRecord,
    CanaryGrantState,
};

use cma_pools::{
    configure_canary_policy, fence_canary_policy, read_canary_grant_slot, replace_canary_grant_slot,
    CanaryPolicyAuthority, CanaryPolicyKind, CanaryPolicyStoreError, CanarySlotReadError,
    CanarySlotWriteError,
};
pub(crate) use cma_pools::{CanaryGrantSlot, CanaryLane};
use mongodb::{bson::Document, ClientSession};

pub(crate) struct CanaryPolicy;

#[derive(Debug, thiserror::Error)]
pub(crate) enum CanaryWriteError {
    #[error("fresh runtime canary admission is closed")]
    Closed,
    #[error("the runtime canary grant or request does not match current authority")]
    Refused,
    #[error("the runtime canary admission is unresolved")]
    Unresolved,
    #[error("the current account is unavailable for canary admission")]
    OwnerUnavailable,
    #[error("insufficient credits")]
    CreditRestricted,
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("runtime canary persistence failed")]
    Driver(#[from] Error),
}

impl From<CanaryPolicyStoreError> for CanaryWriteError {
    // formal: blocked — Map each policy store outcome to its original application error. | MongoDB driver error type and CMA write error | Preserve the driver payload and the exact closed and refused variants. | store::agent_lifecycle_operations::canary_admission::writer_tests::canary_grant_receipt_and_revocation_survive_catalog_reassignment
    fn from(error: CanaryPolicyStoreError) -> Self {
        match error {
            CanaryPolicyStoreError::Mongo(error) => Self::Driver(error),
            CanaryPolicyStoreError::Refused => Self::Refused,
            CanaryPolicyStoreError::Closed => Self::Closed,
        }
    }
}

pub(super) async fn fence_policy(
    database: &Database,
    revision: i64,
    catalog_sha256: &str,
    owner_scope_sha256: &str,
    session: &mut ClientSession,
) -> Result<(), CanaryWriteError> {
    fence_policy_record(
        database,
        CanaryPolicyKind::Fresh,
        revision,
        catalog_sha256,
        owner_scope_sha256,
        session,
    )
    .await
}

pub(in crate::store) async fn fence_retained_policy(
    database: &Database,
    revision: i64,
    catalog_sha256: &str,
    owner_scope_sha256: &str,
    session: &mut ClientSession,
) -> Result<(), CanaryWriteError> {
    fence_policy_record(
        database,
        CanaryPolicyKind::Retained,
        revision,
        catalog_sha256,
        owner_scope_sha256,
        session,
    )
    .await
}

// formal: blocked — Bind the original Settings collection and actual policy authority. | MongoDB collection and CMA write error | fence_canary_policy preserves the policy kind, schema, revision, digests and caller session. | store::agent_lifecycle_operations::canary_admission::writer_tests::canary_grant_receipt_and_revocation_survive_catalog_reassignment
async fn fence_policy_record(
    database: &Database,
    kind: CanaryPolicyKind,
    revision: i64,
    catalog_sha256: &str,
    owner_scope_sha256: &str,
    session: &mut ClientSession,
) -> Result<(), CanaryWriteError> {
    let settings = database.collection::<Document>(crate::store::settings::SETTINGS);
    let authority = CanaryPolicyAuthority {
        kind,
        schema_version: DOCUMENT_SCHEMA_VERSION,
        revision,
        catalog_sha256,
        owner_scope_sha256,
    };
    fence_canary_policy(&settings, &authority, session)
        .await
        .map_err(Into::into)
}

pub(super) async fn fence_owner(
    database: &Database,
    owner: &SubjectId,
    session: &mut ClientSession,
) -> Result<(), CanaryWriteError> {
    if account_deletions::fence_subject_in_session(database, owner, session).await? {
        Err(CanaryWriteError::OwnerUnavailable)
    } else {
        Ok(())
    }
}

// formal: blocked — Forward the owner and original session to the grant slot read. | MongoDB collection and CMA error domain | read_canary_grant_slot preserves the optional stored grant, or returns the original driver error or invalid authority. | store::agent_lifecycle_operations::canary_admission::writer_tests::canary_grant_receipt_and_revocation_survive_catalog_reassignment
pub(super) async fn slot(
    database: &Database,
    owner: &SubjectId,
    lane: CanaryLane,
    session: &mut ClientSession,
) -> Result<Option<CanaryGrantSlot>, CanaryWriteError> {
    let admissions = database.collection::<Document>(crate::store::sandbox_mongo::SANDBOX_ADMISSIONS);
    read_canary_grant_slot(&admissions, owner.as_str(), lane, session)
        .await
        .map_err(|error| match error {
            CanarySlotReadError::Mongo(error) => CanaryWriteError::Driver(error),
            CanarySlotReadError::Invalid => invalid_authority().into(),
        })
}

// formal: blocked — Forward the exact previous and next grant and original session. | MongoDB collection and CMA error domain | replace_canary_grant_slot preserves the owner and lane filter, the server clock and all three error mappings. | store::agent_lifecycle_operations::canary_admission::writer_tests::canary_grant_issuance_and_replacement_use_the_database_clock
pub(super) async fn replace_slot(
    database: &Database,
    owner: &SubjectId,
    lane: CanaryLane,
    expected: Option<&CanaryGrantSlot>,
    next: &CanaryGrantSlot,
    session: &mut ClientSession,
) -> Result<(), CanaryWriteError> {
    let admissions = database.collection::<Document>(crate::store::sandbox_mongo::SANDBOX_ADMISSIONS);
    replace_canary_grant_slot(&admissions, owner.as_str(), lane, expected, next, session)
        .await
        .map_err(|error| match error {
            CanarySlotWriteError::Mongo(error) => CanaryWriteError::Driver(error),
            CanarySlotWriteError::Invalid => invalid_authority().into(),
            CanarySlotWriteError::Refused => CanaryWriteError::Refused,
        })
}

impl CanaryPolicy {
    /// Only an explicit operator command changes the policy revision.
    pub(crate) async fn configure(
        database: &Database,
        expected_revision: i64,
        open: bool,
        catalog_sha256: String,
        owner_scope_sha256: String,
    ) -> Result<i64, CanaryWriteError> {
        Self::configure_record(
            database,
            CanaryPolicyKind::Fresh,
            expected_revision,
            open,
            catalog_sha256,
            owner_scope_sha256,
        )
        .await
    }

    pub(crate) async fn configure_retained(
        database: &Database,
        expected_revision: i64,
        open: bool,
        catalog_sha256: String,
        owner_scope_sha256: String,
    ) -> Result<i64, CanaryWriteError> {
        Self::configure_record(
            database,
            CanaryPolicyKind::Retained,
            expected_revision,
            open,
            catalog_sha256,
            owner_scope_sha256,
        )
        .await
    }

    // formal: blocked — Bind policy configuration to the original majority Settings collection. | MongoDB collection and CMA write error | configure_canary_policy checks both digests and the expected revision and preserves the four guarded update fields. | store::agent_lifecycle_operations::canary_admission::writer_tests::canary_grant_receipt_and_revocation_survive_catalog_reassignment
    async fn configure_record(
        database: &Database,
        kind: CanaryPolicyKind,
        expected_revision: i64,
        open: bool,
        catalog_sha256: String,
        owner_scope_sha256: String,
    ) -> Result<i64, CanaryWriteError> {
        let settings =
            majority_collection::<Document>(database, crate::store::settings::SETTINGS);
        let authority = CanaryPolicyAuthority {
            kind,
            schema_version: DOCUMENT_SCHEMA_VERSION,
            revision: expected_revision,
            catalog_sha256: &catalog_sha256,
            owner_scope_sha256: &owner_scope_sha256,
        };
        configure_canary_policy(&settings, &authority, open)
            .await
            .map_err(Into::into)
    }
}

// formal: blocked — Consume the exact issued grant after reading its release descriptor. | profile digest codec and DateTime record | canary_grant_matches checks the actual grant identity, consent and state before the original checked revision write. | store::agent_lifecycle_operations::canary_admission::writer_tests::concurrent_canary_redemption_replays_after_slot_replacement_and_closure
pub(super) fn consume_grant(
    slot: &CanaryGrantSlot,
    grant_id: &str,
    operation_id: &str,
    digest: &str,
    release: &FrozenRelease,
    policy_revision: i64,
) -> Result<CanaryGrantSlot, CanaryWriteError> {
    let descriptor =
        layer2_core::profiles::content_digest(release).map_err(|_| invalid_authority())?;
    let recorded = CanaryGrantRecord {
        identity: CanaryGrantIdentity {
            id: &slot.id,
            release_key: &slot.release_key,
            manifest_digest: &slot.manifest_digest,
            descriptor_sha256: &slot.descriptor_sha256,
            policy_revision: slot.policy_revision,
        },
        consent_sha256: &slot.consent_sha256,
        state: &slot.state,
    };
    let expected = CanaryGrantIdentity {
        id: grant_id,
        release_key: &release.release_key,
        manifest_digest: digest,
        descriptor_sha256: &descriptor,
        policy_revision,
    };
    if !canary_grant_matches(&recorded, &expected) {
        return Err(CanaryWriteError::Refused);
    }
    Ok(CanaryGrantSlot {
        revision: next_revision(slot.revision)?,
        state: CanaryGrantState::Consumed {
            operation_id: operation_id.to_owned(),
        },
        ..slot.clone()
    })
}

pub(super) fn grant_receipt(
    slot: &CanaryGrantSlot,
    owner: &SubjectId,
    operation_id: &str,
    release: &FrozenRelease,
) -> Result<CanaryAdmission, StoreError> {
    Ok(CanaryAdmission {
        grant_id: slot.id.clone(),
        policy_revision: slot.policy_revision,
        consent_sha256: slot.consent_sha256.clone(),
        grant_expires_at: slot.expires_at,
        release: release.clone(),
        profiles: CanaryProfiles::for_operation(owner, operation_id)?,
        fingerprint: String::new(),
    })
}

// formal: blocked — Preserve the checked revision and the original refusal. | CMA write error and derived Store and MongoDB error conversions | canary_revision_successor checks the increment and only its overflow maps to Refused. | store::agent_lifecycle_operations::canary_admission::writer_tests::canary_grant_receipt_and_revocation_survive_catalog_reassignment
fn next_revision(revision: i64) -> Result<i64, CanaryWriteError> {
    canary_revision_successor(revision).ok_or(CanaryWriteError::Refused)
}

mod commands;
pub(crate) use commands::{FreshCanaryGrant, PrepareCanaryGrant, RevokeCanaryGrant};
