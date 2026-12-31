//! Pure decisions about one creation request and its stored proof.

use crate::creation_evidence::{
    linked_pending, lookup_allows_coverage, lookup_matches_record, permits_created,
    retained_owner_day_coverage, unlinked_pending, PendingEvidence,
};
use crate::creation_legacy::rules::{current_row, legacy_id, LegacyGap, LegacyOperation};
use crate::creation_publication::rules::{creation_settlement_step, SettlementEnd, SettlementStep};
use cma_kit_mongo::transactions::CommitResolution;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Why a creation request gets no answer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreationRefusal {
    /// The key of the request cannot be used.
    Invalid,
    /// The key belongs to another request.
    Conflict,
    /// The account is being deleted.
    Forbidden,
    /// The stored evidence cannot be read or does not allow an answer now.
    Unavailable,
}

/// The epoch and the day in the key of a request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreationPeriod<'a> {
    pub epoch: &'a str,
    pub day: i64,
}

/// The state of a stored proof.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(
    not(verus_keep_ghost),
    derive(Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)
)]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum CreationState<Code> {
    Pending,
    Created { sandbox_id: String },
    Refused { code: Code },
}

/// Rule — A proof is stored under `sandbox` or `agent_bootstrap`.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures operation_name_rule(operation, name)))]
pub fn operation_name(operation: LegacyOperation) -> &'static str {
    match operation {
        LegacyOperation::Sandbox => "sandbox",
        LegacyOperation::AgentBootstrap => "agent_bootstrap",
    }
}

/// What a request and its stored proof must have in common.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ProofFacts<'a> {
    pub deployment: &'a str,
    pub operation: &'a str,
    pub epoch: &'a str,
    pub day: i64,
    pub identity: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredProof<'a> {
    pub version: i64,
    pub facts: ProofFacts<'a>,
    pub generation: &'a str,
    pub operation_id: Option<&'a str>,
}

/// Rule — A stored proof is readable only in the current version, with the deployment, the operation, the epoch and the day of the request, and with exact ids. A readable proof of another identity is a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures stored_proof_rule(stored, asked, current, answer)))]
pub fn stored_proof(
    stored: StoredProof<'_>,
    asked: ProofFacts<'_>,
    current: i64,
) -> Result<(), CreationRefusal> {
    let facts = stored.facts;
    let exact_operation = match stored.operation_id {
        Some(id) => legacy_id(id),
        None => true,
    };
    if stored.version != current
        || facts.deployment != asked.deployment
        || facts.operation != asked.operation
        || facts.epoch != asked.epoch
        || facts.day != asked.day
        || !legacy_id(stored.generation)
        || !exact_operation
    {
        return Err(CreationRefusal::Unavailable);
    }
    if facts.identity != asked.identity {
        return Err(CreationRefusal::Conflict);
    }
    Ok(())
}

/// Rule — A refused period keeps its refusal, and a key without a period cannot be admitted. A key of another epoch is closed.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures admission_period_rule(period, configured, admitted)))]
pub fn admission_period<'a>(
    period: Result<Option<CreationPeriod<'a>>, CreationRefusal>,
    configured: &str,
) -> Result<Option<CreationPeriod<'a>>, CreationRefusal> {
    match period {
        Err(refusal) => Err(refusal),
        Ok(None) => Err(CreationRefusal::Invalid),
        Ok(Some(period)) => {
            if period.epoch == configured {
                Ok(Some(period))
            } else {
                Ok(None)
            }
        }
    }
}

/// How the admission of a request ends.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Debug, PartialEq, Eq))]
pub enum CreationStart<Fence> {
    /// The request may create its Sandbox under this fence.
    Acquired(Fence),
    Existing {
        operation_id: Option<String>,
    },
    Closed,
}

/// One read of an admission, in the order of the reads.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AdmissionSeen {
    /// The stored proof with its operation.
    Proof(Option<Option<String>>),
    Account {
        erasing: bool,
    },
    OwnerDay {
        covered: bool,
    },
}

/// Rule — A stored proof answers with its operation. An account that is being deleted is refused, and a day that its last deletion covers is closed. Everything else goes on.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures admission_end_rule(seen, end)))]
pub fn admission_end<Fence>(
    seen: AdmissionSeen,
) -> Option<Result<CreationStart<Fence>, CreationRefusal>> {
    match seen {
        AdmissionSeen::Proof(Some(operation_id)) => {
            Some(Ok(CreationStart::Existing { operation_id }))
        }
        AdmissionSeen::Account { erasing: true } => Some(Err(CreationRefusal::Forbidden)),
        AdmissionSeen::OwnerDay { covered: false } => Some(Ok(CreationStart::Closed)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const LEASE_MS: i64 = 120_000;

/// The database clock of an admission and the end of its lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdmissionLease {
    pub admitted_ms: i64,
    pub until_ms: i64,
}

/// Rule — Only a day that the certificate admitted gives a lease. It ends two minutes after the clock of that admission.
#[cfg_attr(verus_keep_ghost, verus_spec(lease => ensures admission_lease_rule(clock_ms, lease)))]
pub fn admission_lease(clock_ms: Option<i64>) -> Option<AdmissionLease> {
    let admitted_ms = clock_ms?;
    let until_ms = if admitted_ms > i64::MAX - LEASE_MS {
        i64::MAX
    } else {
        admitted_ms + LEASE_MS
    };
    Some(AdmissionLease {
        admitted_ms,
        until_ms,
    })
}

/// Why a step of an admission failed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Debug))]
pub enum AdmissionFailure<E> {
    Refused(CreationRefusal),
    Driver(E),
}

/// How one attempt ended: its commit was sent, or a step failed. A refusal has no driver label.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AttemptEnd<T, E> {
    Sent(T, CommitResolution<E>),
    Failed {
        transient: Option<bool>,
        failure: AdmissionFailure<E>,
    },
}

/// Rule — Only a confirmed commit gives the result of an attempt. A failure that the driver calls transient and a commit that can be repeated give nothing, so the attempt is made again. A refusal is kept, and every other failure is unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures attempt_answer_rule(end, answer)))]
pub fn attempt_answer<T, E>(end: AttemptEnd<T, E>) -> Result<Option<T>, CreationRefusal> {
    let (value, end) = match end {
        AttemptEnd::Sent(value, sent) => (Some(value), SettlementEnd::Sent(sent)),
        AttemptEnd::Failed { transient, failure } => (
            None,
            SettlementEnd::Failed {
                transient,
                error: failure,
            },
        ),
    };
    match creation_settlement_step(end) {
        SettlementStep::Settled => Ok(value),
        SettlementStep::Again => Ok(None),
        SettlementStep::Refused(AdmissionFailure::Refused(refusal)) => Err(refusal),
        _ => Err(CreationRefusal::Unavailable),
    }
}

/// What a request creates and where, next to the deployment of this store.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestScope<'a> {
    pub operation: LegacyOperation,
    pub deployment: &'a str,
    pub configured: &'a str,
}

/// Rule — Only an Agent bootstrap of the own deployment has a lifecycle operation here.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures own_bootstrap_rule(scope, own)))]
pub fn own_bootstrap(scope: RequestScope<'_>) -> bool {
    matches!(scope.operation, LegacyOperation::AgentBootstrap)
        && scope.deployment == scope.configured
}

/// The proof of an admitted bootstrap that names its operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AdmittedProof<'a> {
    pub record_id: &'a str,
    pub deployment: &'a str,
    pub generation: &'a str,
    pub epoch: &'a str,
    pub day: i64,
    pub operation_id: &'a str,
    pub identity: &'a str,
}

/// The first request of a stored operation and the fence that it was admitted with.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OriginalRequest<'a> {
    pub deployment: &'a str,
    pub record_id: &'a str,
    pub generation: &'a str,
    pub epoch: &'a str,
    /// The period of the key together with the first payload.
    pub period: Option<CreationPeriod<'a>>,
    pub identity: &'a str,
}

/// Rule — An operation belongs to a proof only when its deployment, its fence, its key period and its identity are those of the proof, and when both ids are exact.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures admitted_operation_rule(proof, original, admitted)))]
pub fn admitted_operation(proof: AdmittedProof<'_>, original: OriginalRequest<'_>) -> bool {
    let same_period = match original.period {
        Some(period) => period.epoch == proof.epoch && period.day == proof.day,
        None => false,
    };
    original.deployment == proof.deployment
        && original.record_id == proof.record_id
        && original.generation == proof.generation
        && original.epoch == proof.epoch
        && legacy_id(proof.generation)
        && legacy_id(proof.operation_id)
        && same_period
        && original.identity == proof.identity
}

/// What happens with a refused validation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationRoute<'a> {
    Settle(CreationPeriod<'a>),
    /// A retired epoch can only confirm an earlier refusal.
    Confirm(CreationPeriod<'a>),
}

/// Rule — A refused validation is settled only while the settlement is on, for an own bootstrap, and in the configured epoch. A key of another epoch may only confirm. A key without a period cannot be used.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures validation_route_rule(enabled, scope, period, configured, route)))]
pub fn validation_route<'a>(
    enabled: bool,
    scope: RequestScope<'_>,
    period: Result<Option<CreationPeriod<'a>>, CreationRefusal>,
    configured: &str,
) -> Result<ValidationRoute<'a>, CreationRefusal> {
    if !enabled || !own_bootstrap(scope) {
        return Err(CreationRefusal::Conflict);
    }
    match period {
        Err(refusal) => Err(refusal),
        Ok(None) => Err(CreationRefusal::Invalid),
        Ok(Some(period)) => {
            if period.epoch == configured {
                Ok(ValidationRoute::Settle(period))
            } else {
                Ok(ValidationRoute::Confirm(period))
            }
        }
    }
}

/// What a refusal does after its admission.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Debug, PartialEq, Eq))]
pub enum RefusalWork<Fence> {
    Write(Fence),
    Confirm,
}

/// Rule — A new proof is refused, an existing proof must confirm the refusal, and a closed key is a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(work => ensures refusal_work_rule(start, work)))]
pub fn refusal_work<Fence>(
    start: CreationStart<Fence>,
) -> Result<RefusalWork<Fence>, CreationRefusal> {
    match start {
        CreationStart::Acquired(fence) => Ok(RefusalWork::Write(fence)),
        CreationStart::Existing { .. } => Ok(RefusalWork::Confirm),
        CreationStart::Closed => Err(CreationRefusal::Conflict),
    }
}

/// A stored proof that may confirm a refusal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FoundProof<Ids, Code> {
    pub ids: Ids,
    pub state: CreationState<Code>,
    pub linked: bool,
}

/// Rule — Only a proof without an operation that is refused with the asked code confirms the refusal. A missing or pending proof is not settled yet, and every other proof is a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    requires forall |code: Code| #[trigger] same_code.requires((&code,)),
    ensures refusal_confirmation_rule(found, unsettled, same_code, confirmed)))]
pub fn refusal_confirmation<Ids, Code>(
    found: Option<FoundProof<Ids, Code>>,
    unsettled: CreationRefusal,
    same_code: impl FnOnce(&Code) -> bool,
) -> Result<Ids, CreationRefusal> {
    let Some(found) = found else {
        return Err(unsettled);
    };
    match found.state {
        CreationState::Pending => Err(unsettled),
        CreationState::Created { .. } => Err(CreationRefusal::Conflict),
        CreationState::Refused { code } => {
            if same_code(&code) && !found.linked {
                Ok(found.ids)
            } else {
                Err(CreationRefusal::Conflict)
            }
        }
    }
}

/// What the store reports about a refusal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefusalSeen {
    /// Whether the proof still waited and took the refusal.
    Written(bool),
    /// Whether the stored details are equal to the asked ones.
    Details(bool),
}

/// Rule — A proof that did not take the refusal is unavailable, and other details are a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures refusal_evidence_rule(seen, answer)))]
pub fn refusal_evidence(seen: RefusalSeen) -> Result<(), CreationRefusal> {
    match seen {
        RefusalSeen::Written(true) | RefusalSeen::Details(true) => Ok(()),
        RefusalSeen::Written(false) => Err(CreationRefusal::Unavailable),
        RefusalSeen::Details(false) => Err(CreationRefusal::Conflict),
    }
}

/// Where a lookup finds its evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookupRoute<'a> {
    /// The rows from before the certificate.
    Legacy,
    Proof(CreationPeriod<'a>),
}

/// Rule — A key without a period is looked up in the old rows, and every other key in its proof. A refused period keeps its refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures lookup_route_rule(period, route)))]
pub fn lookup_route<'a>(
    period: Result<Option<CreationPeriod<'a>>, CreationRefusal>,
) -> Result<LookupRoute<'a>, CreationRefusal> {
    match period {
        Err(refusal) => Err(refusal),
        Ok(None) => Ok(LookupRoute::Legacy),
        Ok(Some(period)) => Ok(LookupRoute::Proof(period)),
    }
}

/// What the stored evidence says about a request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Debug, PartialEq, Eq))]
pub enum CreationOutcome<Code> {
    Created {
        generation: String,
        sandbox_id: String,
        operation_id: Option<String>,
    },
    Refused {
        generation: String,
        code: Code,
        operation_id: Option<String>,
    },
    NeverReceived {
        epoch: String,
        day: i64,
    },
    InProgress {
        operation_id: Option<String>,
    },
    Unknown(LegacyGap),
}

/// What a lookup asks for, and the configured epoch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LookupFacts<'a> {
    pub operation: LegacyOperation,
    pub claim: Option<&'a str>,
    pub requested: Option<&'a str>,
    pub epoch: &'a str,
    pub configured: &'a str,
}

/// The parts of a stored proof that a lookup may publish.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProofRow<Code> {
    pub generation: String,
    pub operation_id: Option<String>,
    pub state: CreationState<Code>,
}

/// The answer of a proof, or where its progress is read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Debug, PartialEq, Eq))]
pub enum ProofAnswer<Code> {
    Final(CreationOutcome<Code>),
    /// The lifecycle operation knows the progress.
    Linked(String),
    /// The lease of the proof itself decides.
    Direct,
}

/// Rule — A proof answers only its own operation id and never a claim. A created Sandbox is published with a valid id, and for a bootstrap only with its operation. A refusal is published as it is stored. A pending proof is followed only in the configured epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures proof_answer_rule(proof, lookup, answer)))]
pub fn proof_answer<Code>(
    proof: ProofRow<Code>,
    lookup: LookupFacts<'_>,
) -> Result<ProofAnswer<Code>, CreationRefusal> {
    let stored = match &proof.operation_id {
        Some(id) => Some(id.as_str()),
        None => None,
    };
    if !lookup_matches_record(lookup.claim, lookup.requested, stored) {
        return Err(CreationRefusal::Conflict);
    }
    let linked = proof.operation_id.is_some();
    match proof.state {
        CreationState::Created { sandbox_id } => {
            let sandbox_only = matches!(lookup.operation, LegacyOperation::Sandbox);
            if !permits_created(sandbox_id.as_str(), sandbox_only, linked) {
                return Err(CreationRefusal::Unavailable);
            }
            Ok(ProofAnswer::Final(CreationOutcome::Created {
                generation: proof.generation,
                sandbox_id,
                operation_id: proof.operation_id,
            }))
        }
        CreationState::Refused { code } => Ok(ProofAnswer::Final(CreationOutcome::Refused {
            generation: proof.generation,
            code,
            operation_id: proof.operation_id,
        })),
        CreationState::Pending => {
            if lookup.epoch != lookup.configured {
                return Ok(ProofAnswer::Final(CreationOutcome::Unknown(
                    LegacyGap::CoverageUnavailable,
                )));
            }
            match proof.operation_id {
                Some(id) => Ok(ProofAnswer::Linked(id)),
                None => Ok(ProofAnswer::Direct),
            }
        }
    }
}

/// The version and the status of a row of another store.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusRow<'a> {
    pub version: Option<i64>,
    pub status: Option<&'a str>,
}

/// Rule — A pending proof is in progress while its current operation is live. A failed operation needs its recovery. A missing row, another version and any other status are unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures operation_progress_rule(found, current, id, outcome)))]
pub fn operation_progress<Code>(
    found: Option<StatusRow<'_>>,
    current: i64,
    id: String,
) -> Result<CreationOutcome<Code>, CreationRefusal> {
    let Some(row) = found else {
        return Err(CreationRefusal::Unavailable);
    };
    let Some(status) = row.status else {
        return Err(CreationRefusal::Unavailable);
    };
    if !current_row(row.version, current) {
        return Err(CreationRefusal::Unavailable);
    }
    match linked_pending(status) {
        PendingEvidence::InProgress => Ok(CreationOutcome::InProgress {
            operation_id: Some(id),
        }),
        PendingEvidence::RecoveryRequired => {
            Ok(CreationOutcome::Unknown(LegacyGap::RecoveryRequired))
        }
        PendingEvidence::InvalidOperationStatus => Err(CreationRefusal::Unavailable),
    }
}

/// Rule — A pending proof without an operation is in progress only before its lease ends.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures direct_progress_rule(until_ms, now_ms, outcome)))]
pub fn direct_progress<Code>(until_ms: i64, now_ms: i64) -> CreationOutcome<Code> {
    if unlinked_pending(until_ms, now_ms) {
        CreationOutcome::InProgress { operation_id: None }
    } else {
        CreationOutcome::Unknown(LegacyGap::RecoveryRequired)
    }
}

/// One fact about a request without a proof, in the order of the reads.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AbsenceSeen<'a> {
    Asked {
        claim: Option<&'a str>,
        operation: Option<&'a str>,
    },
    Day {
        closed: bool,
    },
    OwnerDay {
        covered: bool,
    },
}

/// Rule — A request that names a claim or an operation has no evidence without its proof. For every other request the day must be closed, and no later deletion may cover it. Only then nothing is open.
#[cfg_attr(verus_keep_ghost, verus_spec(gap => ensures absence_gap_rule(seen, gap)))]
pub fn absence_gap(seen: AbsenceSeen<'_>) -> Option<LegacyGap> {
    match seen {
        AbsenceSeen::Asked { claim, operation } => {
            if lookup_allows_coverage(claim, operation) {
                None
            } else {
                Some(LegacyGap::NoDurableEvidence)
            }
        }
        AbsenceSeen::Day { closed: false } | AbsenceSeen::OwnerDay { covered: false } => {
            Some(LegacyGap::CoverageUnavailable)
        }
        _ => None,
    }
}

/// Rule — An owner without a deletion is covered on every day. The last deletion must be a current row, and it covers only the days after a completed request. A status or a time that cannot be read is unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(covered =>
    requires (found matches Some(row) && row.status matches Some(status) && status@ == "completed"@)
        ==> request_seconds.requires(()),
    ensures owner_day_rule(found, current, day, request_seconds, covered)))]
pub fn owner_day(
    found: Option<StatusRow<'_>>,
    current: i64,
    day: i64,
    request_seconds: impl FnOnce() -> Option<u64>,
) -> Result<bool, CreationRefusal> {
    let Some(row) = found else {
        return Ok(true);
    };
    if !current_row(row.version, current) {
        return Err(CreationRefusal::Unavailable);
    }
    match retained_owner_day_coverage(day, row.status, request_seconds) {
        Some(covered) => Ok(covered),
        None => Err(CreationRefusal::Unavailable),
    }
}
