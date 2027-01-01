//! Which operation admits one credential issuance, and what follows each try to write it.

use cma_kit_mongo::{guarded::TransitionOutcome, transactions::CommitResolution};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use super::{IssuanceIdentity, IssuanceState};
use crate::sandbox_transactions::takeover_guards::MintState;

#[cfg(verus_keep_ghost)]
include!("admission_rules_spec.rs");

/// The operation under which a credential is issued.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum IssuingOperation {
    Create {
        kind: MajorOpKind,
        phase: OpExecPhase,
        same_sandbox: bool,
        /// Whether the Sandbox waits for another credential.
        pending: bool,
    },
    Revive {
        kind: MajorOpKind,
        phase: OpExecPhase,
        same_sandbox: bool,
    },
    /// The credential maintenance of a running Sandbox.
    Maintenance,
}

// Rule — A Create issues only the first credential of its own Sandbox, a Revive a later one. Both issue only while they execute.
#[cfg_attr(verus_keep_ghost, verus_spec(issues => ensures operation_issues_rule(operation, generation, issues)))]
pub fn operation_issues(operation: IssuingOperation, generation: u64) -> bool {
    match operation {
        IssuingOperation::Create {
            kind,
            phase,
            same_sandbox,
            pending,
        } => {
            matches!(
                kind,
                MajorOpKind::ClaimPreparedSandbox | MajorOpKind::ProvisionSandbox
            ) && matches!(phase, OpExecPhase::Executing)
                && same_sandbox
                && generation == 1
                && !pending
        }
        IssuingOperation::Revive {
            kind,
            phase,
            same_sandbox,
        } => {
            matches!(kind, MajorOpKind::ReviveSandbox)
                && matches!(phase, OpExecPhase::Executing)
                && same_sandbox
        }
        IssuingOperation::Maintenance => true,
    }
}

/// A requested issuance beside the Sandbox and the operation that admit it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RequestedIssuance<'a> {
    /// Each pair names the issuance first.
    pub sandboxes: (&'a str, &'a str),
    pub owners: (&'a str, &'a str),
    pub operations: (&'a str, &'a str),
    pub holders: (&'a str, &'a str),
    pub fences: (u64, u64),
    /// The second is the generation that follows the one of the Sandbox.
    pub generations: (u64, Option<u64>),
    /// Whether the platform issues the credential itself.
    pub managed: bool,
    /// Whether the issuance records its request before it is sent.
    pub prepared: bool,
    pub state: IssuanceState,
}

// Rule — An admitted issuance is an unanswered, recorded request for the next credential, held by the member and the fence of its operation.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures issuance_admitted_rule(request, admitted)))]
pub fn issuance_admitted(request: RequestedIssuance<'_>) -> bool {
    let next = match request.generations.1 {
        Some(next) => next == request.generations.0,
        None => false,
    };
    next && request.sandboxes.0 == request.sandboxes.1
        && request.owners.0 == request.owners.1
        && request.operations.0 == request.operations.1
        && request.holders.0 == request.holders.1
        && request.fences.0 == request.fences.1
        && request.managed
        && request.prepared
        && matches!(request.state, IssuanceState::Unknown)
}

/// The issuance that a Sandbox already has when the next one is requested.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct PreviousIssuance {
    pub same_owner: bool,
    pub same_operation: bool,
    pub generation: u64,
    pub state: IssuanceState,
    /// Whether the revocation of its credential is settled, once that is read.
    pub settled: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReserveStep {
    Refuse,
    /// Read whether the credential of the unanswered issuance is revoked.
    ReadSettlement,
    Replace,
}

// Rule — A later generation of the same owner replaces an issuance only after its credential was accepted or its revocation was settled. The same operation never replaces its own request.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures reserve_step_rule(previous, current, next, step)))]
pub fn reserve_step(previous: PreviousIssuance, current: u64, next: u64) -> ReserveStep {
    if !previous.same_owner
        || previous.same_operation
        || previous.generation > current
        || previous.generation >= next
    {
        return ReserveStep::Refuse;
    }
    match (previous.state, previous.settled) {
        (IssuanceState::Accepted, _) | (IssuanceState::Unknown, Some(true)) => ReserveStep::Replace,
        (IssuanceState::Unknown, None) => ReserveStep::ReadSettlement,
        (IssuanceState::Unknown, Some(false)) => ReserveStep::Refuse,
    }
}

// Rule — A Sandbox without an issuance has never issued only if its counter is missing or zero.
#[cfg_attr(verus_keep_ghost, verus_spec(never => ensures never_issued_rule(present, count, never)))]
pub fn never_issued(present: bool, count: Option<i64>) -> bool {
    !present || matches!(count, Some(0))
}

// Rule — An issuance is written on exactly one row, or inserted where none was.
#[cfg_attr(verus_keep_ghost, verus_spec(written => ensures issuance_written_rule(matched, inserted, written)))]
pub fn issuance_written(matched: u64, inserted: bool) -> bool {
    matched == 1 || inserted
}

/// The revocation guard that the mint of an issuance needs.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MintGuardRequest<'a> {
    NotNeeded,
    Reserve {
        provider_identity: &'a String,
        request_digest: &'a String,
    },
    /// The issuance does not say what it requested.
    Unrecorded,
}

// Rule — Only a Create reserves a guard, and only for its recorded request.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures mint_guard_request_rule(creates, identity, guard)))]
pub fn mint_guard_request(creates: bool, identity: &IssuanceIdentity) -> MintGuardRequest<'_> {
    if !creates {
        return MintGuardRequest::NotNeeded;
    }
    match identity {
        IssuanceIdentity::Prepared {
            provider_identity,
            request_digest,
        } => MintGuardRequest::Reserve {
            provider_identity,
            request_digest,
        },
        IssuanceIdentity::LegacyUnobserved => MintGuardRequest::Unrecorded,
    }
}

// Rule — A debt sees an issuance as accepted exactly if it is accepted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recorded_mint_state_rule(state, result)))]
pub fn recorded_mint_state(state: IssuanceState) -> MintState {
    match state {
        IssuanceState::Unknown => MintState::Unknown,
        IssuanceState::Accepted => MintState::Accepted,
    }
}

/// A minted credential beside the issuance and the Sandbox that accept it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct AcceptedCredential<'a> {
    /// Each pair names the issuance first and the credential second.
    pub sandboxes: (&'a str, &'a str),
    pub owners: (&'a str, &'a str),
    pub generations: (u64, u64),
    pub managed: bool,
    /// Whether its route is the one of the connection that the Sandbox selected.
    pub fits_connection: bool,
}

// Rule — An issuance accepts only its own credential, for the connection that its Sandbox selected.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures credential_accepted_rule(credential, accepted)))]
pub fn credential_accepted(credential: AcceptedCredential<'_>) -> bool {
    credential.sandboxes.0 == credential.sandboxes.1
        && credential.owners.0 == credential.owners.1
        && credential.generations.0 == credential.generations.1
        && credential.managed
        && credential.fits_connection
}

/// What the rows of one transaction allow.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Staged {
    Written,
    Refused,
    /// The operation lost the Sandbox after its request was staged.
    AuthorityLost,
}

// Rule — Nothing is written for an operation that no longer holds its Sandbox. Before the request it is an error, after the mint a refusal that leaves the key to its caller.
#[cfg_attr(verus_keep_ghost, verus_spec(staged => ensures parent_staged_rule(reserves, parent, staged)))]
pub fn parent_staged(reserves: bool, parent: TransitionOutcome) -> Staged {
    match parent {
        TransitionOutcome::Applied => Staged::Written,
        TransitionOutcome::StaleFence | TransitionOutcome::Superseded => {
            if reserves {
                Staged::AuthorityLost
            } else {
                Staged::Refused
            }
        }
    }
}

/// How one try to write an issuance ended: `E` is a refusal and `X` a driver error.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IssuanceEnd<E, X> {
    /// The rows refused the write. `unaborted` is the error of its abort.
    Refused {
        unaborted: Option<X>,
    },
    Custody(E),
    /// The driver failed before the commit.
    Driver {
        transient: bool,
        error: X,
    },
    /// The commit was sent.
    Sent(CommitResolution<X>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum IssuanceNext<E, X> {
    /// Answer whether the issuance was written.
    Answer(bool),
    Refuse(E),
    Again(X),
    Unavailable(X),
}

// Rule — Only a try that surely wrote nothing starts again. An unknown commit is never written again and is left to the reconciliation of the credential.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures issuance_next_rule(end, next)))]
pub fn issuance_next<E, X>(end: IssuanceEnd<E, X>) -> IssuanceNext<E, X> {
    match end {
        IssuanceEnd::Refused { unaborted: None } => IssuanceNext::Answer(false),
        IssuanceEnd::Refused {
            unaborted: Some(error),
        } => IssuanceNext::Unavailable(error),
        IssuanceEnd::Custody(error) => IssuanceNext::Refuse(error),
        IssuanceEnd::Driver { transient, error } => {
            if transient {
                IssuanceNext::Again(error)
            } else {
                IssuanceNext::Unavailable(error)
            }
        }
        IssuanceEnd::Sent(outcome) => match outcome {
            CommitResolution::Committed => IssuanceNext::Answer(true),
            CommitResolution::Retry(error) => IssuanceNext::Again(error),
            CommitResolution::Unknown(error) | CommitResolution::Failed(error) => {
                IssuanceNext::Unavailable(error)
            }
        },
    }
}

/// The exact answer to writing an issuance dispatch intent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MintDispatch<Driver, Store> {
    Reserved,
    Existing,
    StaleFence,
    Superseded,
    Driver(Driver),
    Unavailable(Store),
}

/// Whether the writer may continue, with the original error if it could not answer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MintDispatchAdmission<Driver, Store> {
    Admitted,
    Refused,
    Driver(Driver),
    Unavailable(Store),
}

// Rule — Only a new reservation permits dispatch. Preserve the original driver or store failure.
#[cfg_attr(verus_keep_ghost, verus_spec(admission => ensures mint_dispatch_admission_rule(answer, admission)))]
pub fn mint_dispatch_admission<Driver, Store>(
    answer: MintDispatch<Driver, Store>,
) -> MintDispatchAdmission<Driver, Store> {
    match answer {
        MintDispatch::Reserved => MintDispatchAdmission::Admitted,
        MintDispatch::Existing | MintDispatch::StaleFence | MintDispatch::Superseded => {
            MintDispatchAdmission::Refused
        }
        MintDispatch::Driver(error) => MintDispatchAdmission::Driver(error),
        MintDispatch::Unavailable(error) => MintDispatchAdmission::Unavailable(error),
    }
}
