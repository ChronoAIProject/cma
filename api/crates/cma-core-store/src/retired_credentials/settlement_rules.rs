//! Which credentials a retired Sandbox may give up, as its debts and its stored issuance show it.

use cma_sandbox_domain::{outbox_debt::CredentialTarget, status::SandboxStatus};
use cma_types::CompensationDebtKind;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::credential_issuance::{IssuanceIdentity, IssuanceState};
use crate::outbox_debt_storage::SealedCredentialTargetAuthority;
use crate::DOCUMENT_SCHEMA_VERSION;

#[cfg(verus_keep_ghost)]
include!("settlement_rules_spec.rs");

/// A Sandbox that gives up its credentials, beside the debt that asks for it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RetiredParent<'a> {
    /// Each pair names the stored Sandbox first.
    pub sandboxes: (&'a str, &'a str),
    pub owners: (&'a str, &'a str),
    pub status: SandboxStatus,
    /// Whether the platform issued the credential itself.
    pub managed: bool,
    /// Whether the debt names at least one credential.
    pub named: bool,
}

// Rule — Only the retired Sandbox of the same owner gives up the credentials that its debt names.
#[cfg_attr(verus_keep_ghost, verus_spec(settles => ensures retired_parent_rule(parent, settles)))]
pub fn retired_parent_settles(parent: RetiredParent<'_>) -> bool {
    parent.sandboxes.0 == parent.sandboxes.1
        && parent.owners.0 == parent.owners.1
        && matches!(
            parent.status,
            SandboxStatus::Retiring | SandboxStatus::Retired
        )
        && parent.managed
        && parent.named
}

// Rule — A stored issuance belongs to the Sandbox and the owner of the debt.
#[cfg_attr(verus_keep_ghost, verus_spec(belongs =>
    ensures retired_issuance_rule(sandboxes, owners, belongs)
))]
pub fn retired_issuance_belongs(sandboxes: (&str, &str), owners: (&str, &str)) -> bool {
    sandboxes.0 == sandboxes.1 && owners.0 == owners.1
}

/// The credential that a debt names, by its request or by its key.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum RetiredTarget<'a> {
    Mint {
        operation: &'a str,
        issuer: &'a str,
        digest: &'a str,
    },
    Key {
        issuer: &'a str,
        /// Whether the issuer gives out keys of this form.
        valid: bool,
    },
}

/// The request that the retirement recorded for this credential.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct SealedMint<'a> {
    pub operation: &'a str,
    pub digest: &'a str,
    pub generation: u64,
}

/// The issuance that is still stored for the Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RecordedMint<'a> {
    pub operation: &'a str,
    pub generation: u64,
    pub identity: &'a IssuanceIdentity,
    pub state: IssuanceState,
    /// Whether the retirement recorded no other grant than the issuance.
    pub same_grant: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetiredGeneration {
    /// The debt and the stored issuance disagree.
    Refused,
    /// The generation of the credential, if anything names it.
    Known(Option<u64>),
}

// Rule — The sealed request names the generation. Without one, only the accepted issuance of the same issuer does. A stored issuance with the same request has to agree in everything.
#[cfg_attr(verus_keep_ghost, verus_spec(generation =>
    ensures retired_generation_rule(target, sealed, recorded, generation)
))]
pub fn retired_generation(
    target: RetiredTarget<'_>,
    sealed: Option<SealedMint<'_>>,
    recorded: Option<RecordedMint<'_>>,
) -> RetiredGeneration {
    let (issuer, mint) = match target {
        RetiredTarget::Key { valid: false, .. } => return RetiredGeneration::Refused,
        RetiredTarget::Key { issuer, .. } => (issuer, None),
        RetiredTarget::Mint {
            operation,
            issuer,
            digest,
        } => (issuer, Some((operation, digest))),
    };
    if sealed.is_none() && mint.is_none() {
        return RetiredGeneration::Known(accepted_generation(issuer, recorded));
    }
    if let Some(recorded) = recorded {
        if names_recorded(mint, sealed, recorded)
            && !agrees_with_recorded(issuer, mint, sealed, recorded)
        {
            return RetiredGeneration::Refused;
        }
    }
    RetiredGeneration::Known(match sealed {
        Some(sealed) => Some(sealed.generation),
        None => None,
    })
}

// Rule — An accepted issuance of the same issuer names the generation of a key.
#[cfg_attr(verus_keep_ghost, verus_spec(generation =>
    ensures accepted_generation_rule(issuer, recorded, generation)
))]
pub fn accepted_generation(issuer: &str, recorded: Option<RecordedMint<'_>>) -> Option<u64> {
    let recorded = match recorded {
        Some(recorded) => recorded,
        None => return None,
    };
    match (recorded.state, recorded.identity) {
        (
            IssuanceState::Accepted,
            IssuanceIdentity::Prepared {
                provider_identity, ..
            },
        ) if provider_identity.as_str() == issuer => Some(recorded.generation),
        _ => None,
    }
}

// Rule — The stored issuance is meant when its generation or its request is named.
#[cfg_attr(verus_keep_ghost, verus_spec(named =>
    ensures names_recorded_rule(mint, sealed, recorded, named)
))]
pub fn names_recorded(
    mint: Option<(&str, &str)>,
    sealed: Option<SealedMint<'_>>,
    recorded: RecordedMint<'_>,
) -> bool {
    let sealed = match sealed {
        Some(sealed) => {
            sealed.generation == recorded.generation || sealed.operation == recorded.operation
        }
        None => false,
    };
    let mint = match mint {
        Some((operation, _)) => operation == recorded.operation,
        None => false,
    };
    sealed || mint
}

// Rule — A stored issuance agrees when its issuer, its request, its generation and its grant are the named ones.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees =>
    ensures agrees_with_recorded_rule(issuer, mint, sealed, recorded, agrees)
))]
pub fn agrees_with_recorded(
    issuer: &str,
    mint: Option<(&str, &str)>,
    sealed: Option<SealedMint<'_>>,
    recorded: RecordedMint<'_>,
) -> bool {
    let (provider, digest) = match recorded.identity {
        IssuanceIdentity::Prepared {
            provider_identity,
            request_digest,
        } => (provider_identity.as_str(), request_digest.as_str()),
        IssuanceIdentity::LegacyUnobserved => return false,
    };
    let mint = match mint {
        Some((operation, request)) => operation == recorded.operation && request == digest,
        None => true,
    };
    let sealed = match sealed {
        Some(sealed) => {
            sealed.generation == recorded.generation
                && sealed.operation == recorded.operation
                && sealed.digest == digest
        }
        None => true,
    };
    issuer == provider && mint && sealed && recorded.same_grant
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuppliedRemoval {
    Refuse,
    ReadRevocations,
    Remove,
}

// Rule — A supplied credential is removed only when nothing of its Sandbox waits for a revocation.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures supplied_removal_rule(managed, revocation, step)))]
pub fn supplied_removal(managed: bool, revocation: Option<bool>) -> SuppliedRemoval {
    match (managed, revocation) {
        (true, _) | (_, Some(true)) => SuppliedRemoval::Refuse,
        (false, None) => SuppliedRemoval::ReadRevocations,
        (false, Some(false)) => SuppliedRemoval::Remove,
    }
}

/// A stored credential that a person supplied, beside its retired Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct SuppliedRow<'a> {
    pub schema: i64,
    /// Each pair names the stored row first.
    pub ids: (&'a str, &'a str),
    pub sandboxes: (&'a str, &'a str),
    pub owners: (&'a str, &'a str),
    pub same_source: bool,
    /// Whether the source accepts the key of this row.
    pub accepted: bool,
}

// Rule — Only a whole row of the same Sandbox, owner and source is removed.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures supplied_row_rule(row, matches)))]
pub fn supplied_row_matches(row: SuppliedRow<'_>) -> bool {
    row.schema == DOCUMENT_SCHEMA_VERSION
        && row.ids.0 == row.ids.1
        && row.sandboxes.0 == row.sandboxes.1
        && row.owners.0 == row.owners.1
        && row.same_source
        && row.accepted
}

/// The credentials that the payload of a debt carries.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum DebtPayloadShape {
    Listed,
    /// A debt from before the lists. It may name one request and the keys that were found beside it.
    Migrated {
        request: bool,
        keys: usize,
        unobserved: bool,
    },
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebtNames {
    /// The debt asks for something else than a revocation.
    Refused,
    /// The credentials of the payload.
    Named,
    Nothing,
}

// Rule — A revocation debt names its listed credentials, or the single observed request of an older debt. With an invalid recorded authority it names none.
#[cfg_attr(verus_keep_ghost, verus_spec(names => ensures debt_names_rule(kind, payload, recorded, names)))]
pub fn debt_names(
    kind: CompensationDebtKind,
    payload: DebtPayloadShape,
    recorded: Option<bool>,
) -> DebtNames {
    let named = match payload {
        DebtPayloadShape::Listed => true,
        DebtPayloadShape::Migrated {
            request,
            keys,
            unobserved,
        } => request && keys == 0 && !unobserved,
        DebtPayloadShape::Other => false,
    };
    if !matches!(kind, CompensationDebtKind::CredentialRevoke) {
        DebtNames::Refused
    } else if named && !matches!(recorded, Some(false)) {
        DebtNames::Named
    } else {
        DebtNames::Nothing
    }
}

// Rule — A retained target names the same request or provider key only when its kind and every original coordinate match.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures retirement_target_equal_rule(retained, requested, equal)))]
pub fn retirement_target_equal(retained: &CredentialTarget, requested: &CredentialTarget) -> bool {
    match (retained, requested) {
        (
            CredentialTarget::Mint {
                mint_op_id,
                provider_identity,
                request_digest,
            },
            CredentialTarget::Mint {
                mint_op_id: operation,
                provider_identity: provider,
                request_digest: digest,
            },
        ) => {
            mint_op_id.as_str() == operation.as_str()
                && provider_identity.as_str() == provider.as_str()
                && request_digest.as_str() == digest.as_str()
        }
        (
            CredentialTarget::Key {
                provider_identity,
                provider_key_id,
            },
            CredentialTarget::Key {
                provider_identity: provider,
                provider_key_id: key,
            },
        ) => {
            provider_identity.as_str() == provider.as_str()
                && provider_key_id.as_str() == key.as_str()
        }
        _ => false,
    }
}

// Rule — Use the first exact target in the sealed list, and return no index if none names the request.
#[cfg_attr(verus_keep_ghost, verus_spec(chosen => ensures sealed_target_position_rule(entries@, requested, chosen)))]
pub fn sealed_target_position<Grant>(
    entries: &[SealedCredentialTargetAuthority<Grant>],
    requested: &CredentialTarget,
) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= entries.len(),
        forall|i: int| 0 <= i < index ==> !retirement_target_matches(&(#[trigger] entries@[i]).target, requested),
        decreases entries.len() - index,
    ))]
    while index < entries.len() {
        if retirement_target_equal(&entries[index].target, requested) {
            return Some(index);
        }
        index += 1;
    }
    None
}
