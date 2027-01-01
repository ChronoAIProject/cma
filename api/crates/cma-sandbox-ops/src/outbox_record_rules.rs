//! Decide whether a stored debt record still names its original Home, mint and allocation.

use crate::outbox_claim_metadata::outbox_identity_text_valid;
use crate::outbox_home_rules::{
    confirmed_home_allocation, home_dispatch_fence, home_evidence_id_fits,
};
use crate::outbox_retire_plan_rules::RetirementResourceKind;
use crate::outbox_row_state_rules::OutboxRowClass;
use cma_core_store::outbox_debt_state::{DebtClass, DebtPhase};
use cma_sandbox_domain::outbox_debt::DebtResource;
use cma_types::{AgentId, CompensationDebtKind, OutboxStatus, SandboxId, WorkspaceId};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_record_rules_spec.rs");

/// What the provider's own checks say about a recorded Home request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct HomeRequestFacts<'a> {
    pub valid: bool,
    pub scoped: bool,
    pub native: bool,
    pub sandbox: &'a str,
}

/// Rule — An original dispatch is a valid, scoped and ordinary request of the debt's own Sandbox, within the debt's fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures original_home_dispatch_rule(request, sandbox, dispatch, origin, generation, result)))]
pub fn original_home_dispatch(
    request: HomeRequestFacts<'_>,
    sandbox: &str,
    dispatch: (u64, &str),
    origin: (u64, &str),
    generation: u64,
) -> bool {
    let fence = home_dispatch_fence(dispatch, origin, generation);
    request.valid && request.scoped && !request.native && request.sandbox == sandbox && fence
}

/// The identity that the receipt of a confirmed Home records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum ConfirmedHomeEvidence<'a> {
    Native {
        valid: bool,
        member: Option<&'a str>,
        member_uid: &'a str,
    },
    Ordinary {
        reference: &'a str,
        generation: &'a str,
    },
}

/// Rule — A confirmed Home belongs to the debt's Sandbox, its receipt is valid, and the receipt names the recorded allocation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmed_home_target_rule(home, sandbox, receipt, allocation, evidence, result)))]
pub fn confirmed_home_target(
    home: &str,
    sandbox: &str,
    receipt: bool,
    allocation: (&str, &str),
    evidence: ConfirmedHomeEvidence<'_>,
) -> bool {
    home == sandbox
        && receipt
        && match evidence {
            ConfirmedHomeEvidence::Native {
                valid,
                member,
                member_uid,
            } => {
                let same =
                    confirmed_home_allocation(allocation.0, allocation.1, member, member_uid);
                valid && same
            }
            ConfirmedHomeEvidence::Ordinary {
                reference,
                generation,
            } => reference == allocation.0 && generation == allocation.1,
        }
}

/// Rule — A reservation belongs to the debt's Sandbox and is valid, and so is its Claim when one is recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_reservation_target_rule(home, sandbox, valid, claim, result)))]
pub fn home_reservation_target(
    home: &str,
    sandbox: &str,
    valid: bool,
    claim: Option<bool>,
) -> bool {
    home == sandbox && valid && claim != Some(false)
}

/// Rule — A reservation is final when its observation is valid, names a valid Claim or none, and only extends the recorded cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_reservation_finality_rule(evidence_id, valid, claim, extends, result)))]
pub fn home_reservation_finality(
    evidence_id: &str,
    valid: bool,
    claim: Option<bool>,
    extends: bool,
) -> bool {
    let fits = home_evidence_id_fits(evidence_id);
    fits && valid && extends && claim != Some(false)
}

/// The proof that came with one Home of a group.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum HomeProof<'a> {
    Confirmed,
    Dispatched {
        valid: bool,
        original: bool,
        operation: &'a str,
        receipt_id: Option<&'a str>,
    },
    Reservation {
        finished: bool,
    },
    Mismatched,
}

/// Rule — One Home of a group is final only with a proof of its own target and kind. A delete receipt must be of this debt and carry the evidence ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_target_finality_rule(target, evidence_id, named, debt_key, proof, result)))]
pub fn home_target_finality(
    target: bool,
    evidence_id: &str,
    named: bool,
    debt_key: &str,
    proof: HomeProof<'_>,
) -> bool {
    let fits = home_evidence_id_fits(evidence_id);
    target
        && named
        && fits
        && match proof {
            HomeProof::Confirmed => true,
            HomeProof::Dispatched {
                valid,
                original,
                operation,
                receipt_id,
            } => valid && original && operation == debt_key && receipt_id == Some(evidence_id),
            HomeProof::Reservation { finished } => finished,
            HomeProof::Mismatched => false,
        }
}

/// Rule — A payload is a mint guard when a Sandbox operation stored only the key that it derives itself.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mint_guard_payload_rule(resource, fields, key, derived, result)))]
pub fn mint_guard_payload(
    resource: &DebtResource,
    fields: usize,
    key: &str,
    derived: &str,
) -> bool {
    matches!(resource, DebtResource::Sandbox(_)) && fields == 1 && key == derived
}

/// Rule — A mint guard belongs to a Sandbox, and both its keys are derived from its own origin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mint_guard_identity_rule(resource, debt_key, mint_key, result)))]
pub fn mint_guard_identity(
    resource: &DebtResource,
    debt_key: (&str, &str),
    mint_key: (&str, &str),
) -> bool {
    matches!(resource, DebtResource::Sandbox(_))
        && debt_key.0 == debt_key.1
        && mint_key.0 == mint_key.1
}

/// Rule — Only the resource of a Sandbox is a Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resource_is_sandbox_rule(resource, result)))]
pub fn resource_is_sandbox(resource: &DebtResource) -> bool {
    matches!(resource, DebtResource::Sandbox(_))
}

/// Rule — The origin of a retirement has the kind of the debt's own resource.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_resource_kind_rule(resource, result)))]
pub fn retirement_resource_kind(resource: &DebtResource) -> RetirementResourceKind {
    match resource {
        DebtResource::Sandbox(_) => RetirementResourceKind::Sandbox,
        DebtResource::Workspace(_) => RetirementResourceKind::Workspace,
        DebtResource::Agent(_) => RetirementResourceKind::Agent,
    }
}

/// Rule — A stored resource is read back under its own tag and with its own identifier. Any other tag is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_resource_rule(tag, id, result)))]
pub fn stored_resource(tag: &str, id: String) -> Option<DebtResource> {
    if tag == "sandbox" {
        Some(DebtResource::Sandbox(SandboxId(id)))
    } else if tag == "workspace" {
        Some(DebtResource::Workspace(WorkspaceId(id)))
    } else if tag == "agent" {
        Some(DebtResource::Agent(AgentId(id)))
    } else {
        None
    }
}

/// Rule — A stored kind is one of the four labels that the debt kinds write. Any other text is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_debt_kind_rule(text, result)))]
pub fn stored_debt_kind(text: &str) -> Option<CompensationDebtKind> {
    if text == "credential_revoke" {
        Some(CompensationDebtKind::CredentialRevoke)
    } else if text == "channel_unbind" {
        Some(CompensationDebtKind::ChannelUnbind)
    } else if text == "home_storage_release" {
        Some(CompensationDebtKind::HomeStorageRelease)
    } else if text == "pool_claim_cleanup" {
        Some(CompensationDebtKind::PoolClaimCleanup)
    } else {
        None
    }
}

/// Rule — The phase of a stored debt is its stored status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures debt_phase_rule(status, result)))]
pub fn debt_phase(status: OutboxStatus) -> DebtPhase {
    match status {
        OutboxStatus::GuardPending => DebtPhase::GuardPending,
        OutboxStatus::Pending => DebtPhase::Pending,
        OutboxStatus::Settled => DebtPhase::Settled,
        OutboxStatus::DeadLetter => DebtPhase::DeadLetter,
    }
}

/// Rule — The class of a stored debt is the class of its row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures debt_class_rule(class, result)))]
pub fn debt_class(class: OutboxRowClass) -> DebtClass {
    match class {
        OutboxRowClass::MintGuard => DebtClass::MintGuard,
        OutboxRowClass::CredentialRevoke => DebtClass::CredentialRevoke,
        OutboxRowClass::PoolClaimCleanup => DebtClass::PoolClaimCleanup,
        OutboxRowClass::Other => DebtClass::Other,
    }
}

/// Rule — A migrated Home row records a Home, a runtime or a runtime reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_home_recorded_rule(home, runtime, reservation, result)))]
pub fn historical_home_recorded(home: bool, runtime: bool, reservation: bool) -> bool {
    home || runtime || reservation
}

/// Rule — A recorded allocation generation starts at one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_generation_rule(generation, result)))]
pub fn historical_generation(generation: i64) -> bool {
    generation > 0
}

/// Rule — A field counts when it is stored. Where null stands for absent, null does not count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_field_recorded_rule(stored, null_is_absent, null, result)))]
pub fn historical_field_recorded(stored: bool, null_is_absent: bool, null: bool) -> bool {
    stored && !(null_is_absent && null)
}

/// Rule — A fact that three places may record is recorded when at least one of them has it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recorded_in_any_rule(first, second, third, result)))]
pub fn recorded_in_any(first: bool, second: bool, third: bool) -> bool {
    first || second || third
}

/// One copy of an identity, as its record stores it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordedText<'a> {
    Absent,
    Damaged,
    Text(&'a str),
}

/// What the copies of one identity say together.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepeatedIdentity {
    Agreed,
    Different,
    Damaged,
}

/// Rule — All recorded copies of an identity agree. Of the Home, the request and the receipt, the first copy that differs or cannot be read decides.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repeated_identity_rule(home, request, receipt, result)))]
pub fn repeated_identity(
    home: RecordedText<'_>,
    request: RecordedText<'_>,
    receipt: RecordedText<'_>,
) -> RepeatedIdentity {
    let first = match home {
        RecordedText::Damaged => return RepeatedIdentity::Damaged,
        RecordedText::Text(text) => Some(text),
        RecordedText::Absent => None,
    };
    let known = match (request, first) {
        (RecordedText::Damaged, _) => return RepeatedIdentity::Damaged,
        (RecordedText::Text(text), Some(first)) if first != text => {
            return RepeatedIdentity::Different;
        }
        (RecordedText::Text(text), _) => Some(text),
        (RecordedText::Absent, first) => first,
    };
    match (receipt, known) {
        (RecordedText::Damaged, _) => RepeatedIdentity::Damaged,
        (RecordedText::Text(text), Some(known)) if known != text => RepeatedIdentity::Different,
        _ => RepeatedIdentity::Agreed,
    }
}

/// Rule — A row with a request digest, a full receipt, a native pool or a native authority must pass the complete check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_home_is_complete_rule(digest, full, pool, authority, result)))]
pub fn historical_home_is_complete(digest: bool, full: bool, pool: bool, authority: bool) -> bool {
    digest || full || pool || authority
}

/// Rule — An ordinary receipt without full fields and without native authority has only its storage reference to compare.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reference_only_receipt_rule(native, full, authority, result)))]
pub fn reference_only_receipt(native: bool, full: bool, authority: bool) -> bool {
    !native && !full && !authority
}

/// Rule — A runtime of the original native member has the generation that its Claim requested.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_generation_rule(recorded, requested, result)))]
pub fn same_generation(recorded: i64, requested: i64) -> bool {
    recorded == requested
}

/// The comparisons of a recorded pool with the Home request. An absent cleanup or Claim has no answer.
/// A Claim answers whether it has the pool's request and whether its coordinates are valid.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct HistoricalPool {
    pub home: bool,
    pub policy: bool,
    pub generation: u64,
    pub cleanup: Option<bool>,
    pub claim: Option<(bool, bool)>,
    pub cleanup_claim: Option<(bool, bool)>,
    pub claims_agree: Option<bool>,
}

/// Rule — A recorded pool names the same Home and policy at a generation above zero, and no recorded cleanup or Claim contradicts it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_pool_identity_rule(pool, result)))]
pub fn historical_pool_identity(pool: HistoricalPool) -> bool {
    pool.home
        && pool.policy
        && pool.generation != 0
        && pool.cleanup != Some(false)
        && match pool.claim {
            Some((request, coordinates)) => request && coordinates,
            None => true,
        }
        && match pool.cleanup_claim {
            Some((request, coordinates)) => request && coordinates,
            None => true,
        }
        && pool.claims_agree != Some(false)
}

/// Rule — The native origin of a receipt has the pool's request, and every recorded Claim is its Claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_receipt_claims_rule(request, claim, cleanup_claim, result)))]
pub fn historical_receipt_claims(
    request: bool,
    claim: Option<bool>,
    cleanup_claim: Option<bool>,
) -> bool {
    request && claim != Some(false) && cleanup_claim != Some(false)
}

/// Rule — A native origin needs a valid Claim, a valid request and valid attachment coordinates.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_origin_is_valid_rule(claim, request, attachment, result)))]
pub fn native_origin_is_valid(claim: bool, request: bool, attachment: bool) -> bool {
    claim && request && attachment
}

/// Rule — Every identity of a record has visible text and no control character.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures identities_valid_rule(values, result)))]
pub fn identities_valid(values: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= values@.len(),
        forall|i: int| 0 <= i < index ==> crate::outbox_claim_metadata::outbox_claim_member_rule(#[trigger] values@[i], true),
        decreases values@.len() - index,
    ))]
    while index < values.len() {
        if !outbox_identity_text_valid(values[index]) {
            return false;
        }
        index += 1;
    }
    true
}

/// Rule — A group of Homes is final with one proof for each target, at least one, and no proof that fails.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_group_finality_rule(targets, finals, result)))]
pub fn home_group_finality(targets: usize, finals: &[bool]) -> bool {
    if targets != finals.len() || finals.len() == 0 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= finals@.len(),
        finals@.len() == targets && targets > 0,
        forall|i: int| 0 <= i < index ==> #[trigger] finals@[i],
        decreases finals@.len() - index,
    ))]
    while index < finals.len() {
        if !finals[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// Rule — An absent comparison refuses nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures not_refused_rule(answer, result)))]
pub fn not_refused(answer: Option<bool>) -> bool {
    match answer {
        Some(answer) => answer,
        None => true,
    }
}
