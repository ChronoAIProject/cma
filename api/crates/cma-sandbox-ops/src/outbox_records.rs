//! The stored records of a cleanup debt: their types, their readers and the checks of their identity.

use bson::{doc, Document};
use cma_core_store::outbox_debt_storage::WriterError;
use cma_types::{AgentId, CompensationDebtKind, OutboxStatus, SandboxId, SubjectId, WorkspaceId};
use serde::{Deserialize, Serialize};

use crate::outbox_debt_evidence_rules::{stored_origin_form, StoredOriginForm};
use crate::outbox_retire_plan_rules::{
    RetirementMintTarget, RetirementOriginIdentity, RetirementResourceKind,
};
use crate::outbox_rules::AttemptError;
use crate::outbox_shared_values::{
    CredentialTarget, DebtRef, DebtResource, GuardRef, Origin, PoolClaimCleanupPayload,
    PreparedMintIdentity, UnbindTarget,
};

pub mod fields;
pub mod home_state;
pub mod identity;
pub mod late_mint_watch;
pub mod pool_claim;
pub mod row_state;

use fields::{decode, encode, integer, optional_document, status, string};
use home_state::{HomeReleaseTarget, HomeTarget};
use identity::{nonempty, DebtOriginStorageExt, MintIdentityStorageExt};
use pool_claim::PoolClaimCleanupPayloadExt;

const CREDENTIAL: CompensationDebtKind = CompensationDebtKind::CredentialRevoke;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingIntent {
    CredentialRevoke(Vec<CredentialTarget>),
    ChannelUnbind(Vec<UnbindTarget>),
    HomeStorageRelease(Box<HomeTarget>),
    HomeReservationRelease(Box<layer3_adapter::agent_sandbox::NativePoolCleanup>),
    HomeReleaseGroup(Vec<HomeReleaseTarget>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebtPayload {
    Credentials(Vec<CredentialTarget>),
    Channels(Vec<UnbindTarget>),
    Home(Box<HomeTarget>),
    HomeReservation(Box<layer3_adapter::agent_sandbox::NativePoolCleanup>),
    HomeGroup(Vec<HomeReleaseTarget>),
    MigratedCredential {
        mint: Option<CredentialTarget>,
        key_ids: Vec<String>,
        unobserved: bool,
    },
    MigratedHome(Document),
    PoolClaimCleanup(Box<PoolClaimCleanupPayload>),
    Invalid(AttemptError),
}

// formal: blocked — Decode and validate the recorded mint request. | BSON boundary | The stored document is outside the proof. | outbox::debt_store_mongo_tests::outbox_writer_guard_activation_and_clear_are_fenced
pub fn prepared(row: &Document) -> Result<Option<PreparedMintIdentity>, WriterError> {
    let prepared = optional_document(row, "prepared")?
        .map(decode)
        .transpose()?;
    if let Some(identity) = &prepared {
        PreparedMintIdentity::validate(identity)?;
    }
    Ok(prepared)
}

// formal: blocked — Read the stored fence and refuse a negative one. | BSON boundary | The stored document is outside the proof. | outbox::debt_store_mongo_tests::d1_outbox_exact_retire_group_requires_every_key_settled
pub fn fence(row: &Document) -> Result<u64, WriterError> {
    u64::try_from(integer(row, "op_fence")?)
        .map_err(|_| WriterError::Invalid("stored origin fence"))
}

// formal: core — Ask which of the three origin fields are stored, then decode all of them. Only a row without any of them has no origin. | BSON boundary | The stored document is outside the proof. | outbox_debt_evidence_rules::stored_origin_form
pub fn native_origin(row: &Document) -> Result<Option<Origin>, WriterError> {
    let form = stored_origin_form(
        row.contains_key("resource_kind"),
        row.contains_key("resource_id"),
        row.contains_key("op_id"),
    );
    if form == StoredOriginForm::Legacy {
        return Ok(None);
    }
    let id = string(row, "resource_id")?.to_owned();
    let resource = match string(row, "resource_kind")? {
        "sandbox" => DebtResource::Sandbox(SandboxId(id)),
        "workspace" => DebtResource::Workspace(WorkspaceId(id)),
        "agent" => DebtResource::Agent(AgentId(id)),
        _ => return Err(WriterError::Invalid("stored resource kind")),
    };
    let origin = Origin {
        resource,
        op_id: string(row, "op_id")?.to_owned(),
        sandbox_id: SandboxId(string(row, "sandbox_id")?.to_owned()),
        owner_id: SubjectId::new(string(row, "owner_id")?),
        op_fence: fence(row)?,
        write_fence: fence(row)?,
    };
    origin.validate()?;
    match form {
        StoredOriginForm::Recorded => Ok(Some(origin)),
        // The decoder above already refuses the first absent field.
        StoredOriginForm::Partial | StoredOriginForm::Legacy => {
            Err(WriterError::Invalid("stored resource origin"))
        }
    }
}

// formal: no decision — Translate the four stored kind names and refuse any other.
pub fn kind(row: &Document) -> Result<CompensationDebtKind, WriterError> {
    match string(row, "kind")? {
        "credential_revoke" => Ok(CREDENTIAL),
        "channel_unbind" => Ok(CompensationDebtKind::ChannelUnbind),
        "home_storage_release" => Ok(CompensationDebtKind::HomeStorageRelease),
        "pool_claim_cleanup" => Ok(CompensationDebtKind::PoolClaimCleanup),
        _ => Err(WriterError::Invalid("stored debt kind")),
    }
}

// formal: no decision — Borrow every source coordinate from the original typed resource.
pub fn origin_identity(origin: &Origin) -> RetirementOriginIdentity<'_> {
    let kind = match &origin.resource {
        DebtResource::Sandbox(_) => RetirementResourceKind::Sandbox,
        DebtResource::Workspace(_) => RetirementResourceKind::Workspace,
        DebtResource::Agent(_) => RetirementResourceKind::Agent,
    };
    RetirementOriginIdentity {
        kind,
        resource: crate::outbox_shared_values::debt_resource_text(&origin.resource).0,
        sandbox: origin.sandbox_id.as_str(),
        owner: origin.owner_id.as_str(),
    }
}

// formal: no decision — Borrow each coordinate from the original typed Mint target.
pub fn mint_projection(target: &CredentialTarget) -> Option<RetirementMintTarget<'_>> {
    match target {
        CredentialTarget::Mint {
            mint_op_id,
            provider_identity,
            request_digest,
        } => Some(RetirementMintTarget {
            operation: mint_op_id,
            provider: provider_identity,
            digest: request_digest,
        }),
        CredentialTarget::Key { .. } => None,
    }
}

// formal: core — Refuse a fence above the signed range. | outbox_stored_fields_rules::stored_signed_fence
pub fn signed(value: u64) -> Result<i64, WriterError> {
    crate::outbox_stored_fields_rules::stored_signed_fence(value)
        .ok_or(WriterError::Invalid("BSON integer range"))
}
