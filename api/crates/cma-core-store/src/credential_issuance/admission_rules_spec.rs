verus! {

pub open spec fn operation_issues_rule(
    operation: IssuingOperation, generation: u64, issues: bool,
) -> bool {
    match operation {
        IssuingOperation::Create { kind, phase, same_sandbox, pending } => issues == (
            (kind is ClaimPreparedSandbox || kind is ProvisionSandbox) && phase is Executing
                && same_sandbox && generation == 1 && !pending),
        IssuingOperation::Revive { kind, phase, same_sandbox } => issues == (
            kind is ReviveSandbox && phase is Executing && same_sandbox),
        IssuingOperation::Maintenance => issues,
    }
}

pub open spec fn issuance_admitted_rule(request: RequestedIssuance<'_>, admitted: bool) -> bool {
    admitted == (request.generations.1 == Some(request.generations.0)
        && request.sandboxes.0@ == request.sandboxes.1@
        && request.owners.0@ == request.owners.1@
        && request.operations.0@ == request.operations.1@
        && request.holders.0@ == request.holders.1@
        && request.fences.0 == request.fences.1
        && request.managed && request.prepared && request.state is Unknown)
}

pub open spec fn issuance_follows(previous: PreviousIssuance, current: u64, next: u64) -> bool {
    &&& previous.same_owner && !previous.same_operation
    &&& previous.generation <= current && previous.generation < next
}

pub open spec fn reserve_step_rule(
    previous: PreviousIssuance, current: u64, next: u64, step: ReserveStep,
) -> bool {
    &&& step is Replace <==> issuance_follows(previous, current, next)
        && (previous.state is Accepted || previous.settled == Some(true))
    &&& step is ReadSettlement <==> issuance_follows(previous, current, next)
        && previous.state is Unknown && previous.settled is None
}

pub open spec fn never_issued_rule(present: bool, count: Option<i64>, never: bool) -> bool {
    never == (!present || count == Some(0i64))
}

pub open spec fn issuance_written_rule(matched: u64, inserted: bool, written: bool) -> bool {
    written == (matched == 1 || inserted)
}

pub open spec fn mint_guard_request_rule(
    creates: bool, identity: &IssuanceIdentity, guard: MintGuardRequest<'_>,
) -> bool {
    &&& guard is NotNeeded <==> !creates
    &&& guard is Unrecorded <==> creates && identity is LegacyUnobserved
    &&& guard matches MintGuardRequest::Reserve { provider_identity: provider, request_digest: request }
        ==> *identity matches IssuanceIdentity::Prepared { provider_identity, request_digest }
            && *provider == provider_identity && *request == request_digest
}

pub open spec fn recorded_mint_state_rule(state: IssuanceState, result: MintState) -> bool {
    &&& result is Accepted <==> state is Accepted
    &&& result is Unknown <==> state is Unknown
}

pub open spec fn credential_accepted_rule(credential: AcceptedCredential<'_>, accepted: bool) -> bool {
    accepted == (credential.sandboxes.0@ == credential.sandboxes.1@
        && credential.owners.0@ == credential.owners.1@
        && credential.generations.0 == credential.generations.1
        && credential.managed && credential.fits_connection)
}

pub open spec fn parent_staged_rule(
    reserves: bool, parent: TransitionOutcome, staged: Staged,
) -> bool {
    &&& staged is Written <==> parent is Applied
    &&& staged is AuthorityLost <==> reserves && !(parent is Applied)
}

pub open spec fn issuance_next_rule<E, X>(
    end: IssuanceEnd<E, X>, next: IssuanceNext<E, X>,
) -> bool {
    match end {
        IssuanceEnd::Refused { unaborted: None } => next == IssuanceNext::<E, X>::Answer(false),
        IssuanceEnd::Refused { unaborted: Some(error) } => next == IssuanceNext::<E, X>::Unavailable(error),
        IssuanceEnd::Custody(error) => next == IssuanceNext::<E, X>::Refuse(error),
        IssuanceEnd::Driver { transient: true, error } => next == IssuanceNext::<E, X>::Again(error),
        IssuanceEnd::Driver { transient: false, error } => next == IssuanceNext::<E, X>::Unavailable(error),
        IssuanceEnd::Sent(outcome) => match outcome {
            CommitResolution::Committed => next == IssuanceNext::<E, X>::Answer(true),
            CommitResolution::Retry(error) => next == IssuanceNext::<E, X>::Again(error),
            CommitResolution::Unknown(error) => next == IssuanceNext::<E, X>::Unavailable(error),
            CommitResolution::Failed(error) => next == IssuanceNext::<E, X>::Unavailable(error),
        },
    }
}

pub open spec fn mint_dispatch_admission_rule<Driver, Store>(
    answer: MintDispatch<Driver, Store>, admission: MintDispatchAdmission<Driver, Store>,
) -> bool {
    &&& (admission is Admitted) <==> (answer is Reserved)
    &&& (admission is Refused) <==> (answer is Existing || answer is StaleFence || answer is Superseded)
    &&& match answer {
        MintDispatch::Driver(error) => admission == MintDispatchAdmission::<Driver, Store>::Driver(error),
        MintDispatch::Unavailable(error) => admission == MintDispatchAdmission::<Driver, Store>::Unavailable(error),
        _ => true,
    }
}

}
