use super::super::creation_evidence::{creation_owner_day_coverage, creation_sandbox_id};
use super::super::creation_legacy::rules::exact_legacy_id;

verus! {

pub open spec fn operation_name_rule(operation: LegacyOperation, name: &str) -> bool {
    match operation {
        LegacyOperation::Sandbox => name@ == "sandbox"@,
        LegacyOperation::AgentBootstrap => name@ == "agent_bootstrap"@,
    }
}

/// The stored facts are those of the request. The identity is judged apart.
pub open spec fn same_request(stored: ProofFacts, asked: ProofFacts) -> bool {
    &&& stored.deployment@ == asked.deployment@
    &&& stored.operation@ == asked.operation@
    &&& stored.epoch@ == asked.epoch@
    &&& stored.day == asked.day
}

pub open spec fn readable_proof(stored: StoredProof, asked: ProofFacts, current: i64) -> bool {
    &&& stored.version == current
    &&& same_request(stored.facts, asked)
    &&& exact_legacy_id(stored.generation)
    &&& (stored.operation_id matches Some(id) ==> exact_legacy_id(id))
}

pub open spec fn stored_proof_rule(
    stored: StoredProof, asked: ProofFacts, current: i64, answer: Result<(), CreationRefusal>,
) -> bool {
    match answer {
        Ok(_) => readable_proof(stored, asked, current) && stored.facts.identity@ == asked.identity@,
        Err(CreationRefusal::Conflict) => readable_proof(stored, asked, current) && stored.facts.identity@ != asked.identity@,
        Err(CreationRefusal::Unavailable) => !readable_proof(stored, asked, current),
        Err(_) => false,
    }
}

pub open spec fn admission_period_rule(
    period: Result<Option<CreationPeriod>, CreationRefusal>, configured: &str,
    admitted: Result<Option<CreationPeriod>, CreationRefusal>,
) -> bool {
    match period {
        Err(refusal) => admitted == Err::<Option<CreationPeriod>, _>(refusal),
        Ok(None) => admitted == Err::<Option<CreationPeriod>, _>(CreationRefusal::Invalid),
        Ok(Some(own)) => if own.epoch@ == configured@ {
            admitted == period
        } else {
            admitted == Ok::<Option<CreationPeriod>, CreationRefusal>(None)
        },
    }
}

pub open spec fn admission_end_rule<Fence>(
    seen: AdmissionSeen, end: Option<Result<CreationStart<Fence>, CreationRefusal>>,
) -> bool {
    match seen {
        AdmissionSeen::Proof(Some(operation)) => end == Some(Ok::<_, CreationRefusal>(CreationStart::<Fence>::Existing { operation_id: operation })),
        AdmissionSeen::Proof(None) => end is None,
        AdmissionSeen::Account { erasing } => end == if erasing { Some(Err::<CreationStart<Fence>, _>(CreationRefusal::Forbidden)) } else { None },
        AdmissionSeen::OwnerDay { covered } => end == if covered { None } else { Some(Ok::<_, CreationRefusal>(CreationStart::<Fence>::Closed)) },
    }
}

pub open spec fn admission_lease_rule(clock_ms: Option<i64>, lease: Option<AdmissionLease>) -> bool {
    match clock_ms {
        None => lease is None,
        Some(clock) => {
            &&& lease matches Some(own)
            &&& own.admitted_ms == clock
            &&& own.until_ms as int == (if clock + 120_000 > i64::MAX { i64::MAX as int } else { clock + 120_000 })
        },
    }
}

/// The refusal of a failure that is not repeated.
pub open spec fn kept_refusal<E>(failure: AdmissionFailure<E>) -> CreationRefusal {
    match failure {
        AdmissionFailure::Refused(refusal) => refusal,
        AdmissionFailure::Driver(_) => CreationRefusal::Unavailable,
    }
}

pub open spec fn attempt_answer_rule<T, E>(end: AttemptEnd<T, E>, answer: Result<Option<T>, CreationRefusal>) -> bool {
    match end {
        AttemptEnd::Sent(value, CommitResolution::Committed) => answer == Ok::<_, CreationRefusal>(Some(value)),
        AttemptEnd::Sent(_, CommitResolution::Retry(_)) => answer == Ok::<Option<T>, CreationRefusal>(None),
        AttemptEnd::Sent(_, CommitResolution::Unknown(_)) => answer == Err::<Option<T>, _>(CreationRefusal::Unavailable),
        AttemptEnd::Sent(_, CommitResolution::Failed(_)) => answer == Err::<Option<T>, _>(CreationRefusal::Unavailable),
        AttemptEnd::Failed { transient, failure } => if transient == Some(true) {
            answer == Ok::<Option<T>, CreationRefusal>(None)
        } else {
            answer == Err::<Option<T>, _>(kept_refusal(failure))
        },
    }
}

pub open spec fn own_bootstrap_rule(scope: RequestScope, own: bool) -> bool {
    own <==> scope.operation is AgentBootstrap && scope.deployment@ == scope.configured@
}

pub open spec fn same_fence(proof: AdmittedProof, original: OriginalRequest) -> bool {
    &&& original.record_id@ == proof.record_id@
    &&& original.generation@ == proof.generation@
    &&& original.epoch@ == proof.epoch@
}

pub open spec fn admitted_operation_rule(proof: AdmittedProof, original: OriginalRequest, admitted: bool) -> bool {
    admitted <==> {
        &&& original.deployment@ == proof.deployment@
        &&& same_fence(proof, original)
        &&& exact_legacy_id(proof.generation)
        &&& exact_legacy_id(proof.operation_id)
        &&& (original.period matches Some(period) && period.epoch@ == proof.epoch@ && period.day == proof.day)
        &&& original.identity@ == proof.identity@
    }
}

pub open spec fn validation_route_rule(
    enabled: bool, scope: RequestScope, period: Result<Option<CreationPeriod>, CreationRefusal>, configured: &str,
    route: Result<ValidationRoute, CreationRefusal>,
) -> bool {
    if !(enabled && own_bootstrap_rule(scope, true)) {
        route == Err::<ValidationRoute, _>(CreationRefusal::Conflict)
    } else {
        match period {
            Err(refusal) => route == Err::<ValidationRoute, _>(refusal),
            Ok(None) => route == Err::<ValidationRoute, _>(CreationRefusal::Invalid),
            Ok(Some(key)) => route == Ok::<_, CreationRefusal>(if key.epoch@ == configured@ {
                ValidationRoute::Settle(key)
            } else {
                ValidationRoute::Confirm(key)
            }),
        }
    }
}

pub open spec fn refusal_work_rule<Fence>(start: CreationStart<Fence>, work: Result<RefusalWork<Fence>, CreationRefusal>) -> bool {
    match start {
        CreationStart::Acquired(fence) => work == Ok::<_, CreationRefusal>(RefusalWork::Write(fence)),
        CreationStart::Existing { .. } => work == Ok::<_, CreationRefusal>(RefusalWork::<Fence>::Confirm),
        CreationStart::Closed => work == Err::<RefusalWork<Fence>, _>(CreationRefusal::Conflict),
    }
}

#[verifier::prophetic]
pub open spec fn refusal_confirmation_rule<Ids, Code, F: FnOnce(&Code) -> bool>(
    found: Option<FoundProof<Ids, Code>>, unsettled: CreationRefusal, same_code: F,
    confirmed: Result<Ids, CreationRefusal>,
) -> bool {
    match found {
        None => confirmed == Err::<Ids, _>(unsettled),
        Some(proof) => match proof.state {
            CreationState::Pending => confirmed == Err::<Ids, _>(unsettled),
            CreationState::Created { .. } => confirmed == Err::<Ids, _>(CreationRefusal::Conflict),
            CreationState::Refused { code } => exists |same: bool| #[trigger] same_code.ensures((&code,), same)
                && confirmed == if same && !proof.linked { Ok(proof.ids) } else { Err::<Ids, _>(CreationRefusal::Conflict) },
        },
    }
}

pub open spec fn refusal_evidence_rule(seen: RefusalSeen, answer: Result<(), CreationRefusal>) -> bool {
    match seen {
        RefusalSeen::Written(written) => if written { answer is Ok } else { answer == Err::<(), _>(CreationRefusal::Unavailable) },
        RefusalSeen::Details(equal) => if equal { answer is Ok } else { answer == Err::<(), _>(CreationRefusal::Conflict) },
    }
}

pub open spec fn lookup_route_rule(
    period: Result<Option<CreationPeriod>, CreationRefusal>, route: Result<LookupRoute, CreationRefusal>,
) -> bool {
    match period {
        Err(refusal) => route == Err::<LookupRoute, _>(refusal),
        Ok(None) => route == Ok::<LookupRoute, CreationRefusal>(LookupRoute::Legacy),
        Ok(Some(key)) => route == Ok::<_, CreationRefusal>(LookupRoute::Proof(key)),
    }
}

/// The proof may answer: no claim is named, and a named operation is the stored one.
pub open spec fn answers_lookup(stored: Option<String>, lookup: LookupFacts) -> bool {
    &&& lookup.claim is None
    &&& (lookup.requested matches Some(id) ==> (stored matches Some(own) && own@ == id@))
}

/// The id may be published for this operation.
pub open spec fn publishes_sandbox(sandbox_id: Seq<char>, operation: LegacyOperation, linked: bool) -> bool {
    &&& exists |text: &str| text@ == sandbox_id && #[trigger] creation_sandbox_id(text, true)
    &&& (operation is Sandbox || linked)
}

pub open spec fn proof_answer_rule<Code>(
    proof: ProofRow<Code>, lookup: LookupFacts, answer: Result<ProofAnswer<Code>, CreationRefusal>,
) -> bool {
    let (generation, operation_id) = (proof.generation, proof.operation_id);
    match answer {
        Err(CreationRefusal::Conflict) => !answers_lookup(operation_id, lookup),
        Err(CreationRefusal::Unavailable) => {
            &&& answers_lookup(operation_id, lookup)
            &&& proof.state matches CreationState::Created { sandbox_id }
                && (!(lookup.operation is Sandbox || operation_id is Some)
                    || exists |text: &str| text@ == sandbox_id@ && !#[trigger] creation_sandbox_id(text, true))
        },
        Err(_) => false,
        Ok(found) => answers_lookup(operation_id, lookup) && match proof.state {
            CreationState::Created { sandbox_id } => {
                &&& publishes_sandbox(sandbox_id@, lookup.operation, operation_id is Some)
                &&& found == ProofAnswer::Final(CreationOutcome::<Code>::Created { generation, sandbox_id, operation_id })
            },
            CreationState::Refused { code } => found == ProofAnswer::Final(CreationOutcome::Refused { generation, code, operation_id }),
            CreationState::Pending => found == if lookup.epoch@ != lookup.configured@ {
                ProofAnswer::Final(CreationOutcome::<Code>::Unknown(LegacyGap::CoverageUnavailable))
            } else {
                match operation_id {
                    Some(id) => ProofAnswer::<Code>::Linked(id),
                    None => ProofAnswer::<Code>::Direct,
                }
            },
        },
    }
}

pub open spec fn live_status(status: Seq<char>) -> bool {
    status == "queued"@ || status == "running"@ || status == "ready"@ || status == "waiting_for_connection"@
}

pub open spec fn operation_progress_rule<Code>(
    found: Option<StatusRow>, current: i64, id: String, outcome: Result<CreationOutcome<Code>, CreationRefusal>,
) -> bool {
    let live = found matches Some(row) && row.version == Some(current) && (row.status matches Some(status) && live_status(status@));
    let failed = found matches Some(row) && row.version == Some(current) && (row.status matches Some(status) && status@ == "failed"@);
    match outcome {
        Ok(CreationOutcome::InProgress { operation_id }) => live && operation_id == Some(id),
        Ok(CreationOutcome::Unknown(gap)) => failed && gap is RecoveryRequired,
        Ok(_) => false,
        Err(refusal) => !live && !failed && refusal is Unavailable,
    }
}

pub open spec fn direct_progress_rule<Code>(until_ms: i64, now_ms: i64, outcome: CreationOutcome<Code>) -> bool {
    outcome == if now_ms < until_ms {
        CreationOutcome::<Code>::InProgress { operation_id: None }
    } else {
        CreationOutcome::<Code>::Unknown(LegacyGap::RecoveryRequired)
    }
}

pub open spec fn absence_gap_rule(seen: AbsenceSeen, gap: Option<LegacyGap>) -> bool {
    match seen {
        AbsenceSeen::Asked { claim, operation } => gap == if claim is None && operation is None { None } else { Some(LegacyGap::NoDurableEvidence) },
        AbsenceSeen::Day { closed } => gap == if closed { None } else { Some(LegacyGap::CoverageUnavailable) },
        AbsenceSeen::OwnerDay { covered } => gap == if covered { None } else { Some(LegacyGap::CoverageUnavailable) },
    }
}

#[verifier::prophetic]
pub open spec fn owner_day_rule<F: FnOnce() -> Option<u64>>(
    found: Option<StatusRow>, current: i64, day: i64, request_seconds: F, covered: Result<bool, CreationRefusal>,
) -> bool {
    match found {
        None => covered == Ok::<bool, CreationRefusal>(true),
        Some(row) => if row.version != Some(current) {
            covered == Err::<bool, _>(CreationRefusal::Unavailable)
        } else {
            match covered {
                Ok(answer) => creation_owner_day_coverage(day, row.status, request_seconds, Some(answer)),
                Err(refusal) => refusal is Unavailable && creation_owner_day_coverage(day, row.status, request_seconds, None),
            }
        },
    }
}

}
