verus! {

pub open spec fn credential_scope_digest_input_result<'a, Source, Service, Connection>(
    source: &'a Source,
    reaches: Vec<Service>,
    connection: Option<&'a Connection>,
    floor: u64,
    fields: &(&'a Source, Vec<Service>, Option<&'a Connection>, u64),
) -> bool {
    &&& fields.0 == source
    &&& fields.1@ == reaches@
    &&& fields.2 == connection
    &&& fields.3 == floor
}

#[verifier::prophetic]
pub open spec fn one_provider_answer<Input, Output, Read: FnOnce(Input) -> Output>(
    read: Read,
    input: Input,
) -> bool {
    &&& read.requires((input,))
    &&& (exists|answer: Output| #[trigger] read.ensures((input,), answer))
    &&& (forall|left: Output, right: Output| #[trigger] read.ensures((input,), left)
        && #[trigger] read.ensures((input,), right) ==> left == right)
}

#[verifier::prophetic]
pub open spec fn one_renewal_record_answer<Value, Error, Decode>(decode: Decode, value: Value) -> bool
where
    Decode: FnOnce(Value) -> Result<(u64, String), Error>,
{
    &&& decode.requires((value,))
    &&& (exists|answer: Result<(u64, String), Error>| #[trigger] decode.ensures((value,), answer))
    &&& (forall|left: Result<(u64, String), Error>, right: Result<(u64, String), Error>|
        #[trigger] decode.ensures((value,), left) && #[trigger] decode.ensures((value,), right)
            ==> match (left, right) {
                (Ok((generation, scope)), Ok((same_generation, same_scope))) =>
                    generation == same_generation && scope@ == same_scope@,
                _ => left == right,
            })
}

#[verifier::prophetic]
pub open spec fn one_renewal_scope_answer<Error, Scope>(scope: Scope) -> bool
where
    Scope: FnOnce(()) -> Result<String, Error>,
{
    &&& scope.requires(((),))
    &&& (exists|answer: Result<String, Error>| #[trigger] scope.ensures(((),), answer))
    &&& (forall|left: Result<String, Error>, right: Result<String, Error>|
        #[trigger] scope.ensures(((),), left) && #[trigger] scope.ensures(((),), right)
            ==> match (left, right) {
                (Ok(digest), Ok(same_digest)) => digest@ == same_digest@,
                _ => left == right,
            })
}

#[verifier::prophetic]
pub open spec fn next_renewal_and_scope_result<Error, Scope: FnOnce(()) -> Result<String, Error>>(
    current: u64, conflict: &Error, scope: Scope, result: &Result<(u64, String), Error>,
) -> bool {
    if current == u64::MAX {
        *result == Err(*conflict)
    } else {
        exists|observed: Result<String, Error>| #[trigger] scope.ensures(((),), observed)
            && match observed {
                Err(error) => *result == Err(error),
                Ok(fingerprint) => result matches Ok((generation, actual))
                    && *generation as int == current as int + 1 && actual@ == fingerprint@,
            }
    }
}

#[verifier::prophetic]
pub open spec fn renewal_questions<Value, Error, Decode, Scope>(
    column: RenewalColumn<Value>, current: u64, decode: Decode, scope: Scope,
) -> bool
where
    Decode: FnOnce(Value) -> Result<(u64, String), Error>,
    Scope: FnOnce(()) -> Result<String, Error>,
{
    column matches RenewalColumn::Present(value) ==> {
        &&& one_renewal_record_answer(decode, value)
        &&& (forall|decoded: (u64, String)| #[trigger] decode.ensures((value,), Ok(decoded))
            && decoded.0 as int == current as int + 1 ==> one_renewal_scope_answer(scope))
    }
}

#[verifier::prophetic]
pub open spec fn admitted_renewal_result<Value, Error, Decode, Scope>(
    column: RenewalColumn<Value>, current: u64, conflict: &Error,
    decode: Decode, scope: Scope, result: &Result<Option<u64>, Error>,
) -> bool
where
    Decode: FnOnce(Value) -> Result<(u64, String), Error>,
    Scope: FnOnce(()) -> Result<String, Error>,
{
    match column {
        RenewalColumn::Missing | RenewalColumn::Null => *result == Ok(None),
        RenewalColumn::Present(value) => exists|decoded: Result<(u64, String), Error>|
            #[trigger] decode.ensures((value,), decoded) && match decoded {
                Err(error) => *result == Err(error),
                Ok((generation, stored_scope)) if generation as int == current as int + 1 =>
                    exists|observed: Result<String, Error>|
                        #[trigger] scope.ensures(((),), observed) && match observed {
                            Err(error) => *result == Err(error),
                            Ok(computed) if stored_scope@ == computed@ => *result == Ok(Some(generation)),
                            Ok(_) => *result == Err(*conflict),
                        },
                Ok(_) => *result == Err(*conflict),
            },
    }
}

#[verifier::prophetic]
pub open spec fn verified_revive_source_result<'a, Source, ImageError, Error, Read: FnOnce(()) -> Result<&'a str, ImageError>>(
    source: Option<(Source, &'a str)>,
    read_image: Read,
    unverified: &Error,
    result: &Result<Source, Error>,
) -> bool {
    match source {
        None => *result == Err(*unverified),
        Some((source, expected)) => exists|stored: Result<&'a str, ImageError>|
            #[trigger] read_image.ensures(((),), stored) &&
            if stored matches Ok(image) && image@ == expected@ {
                *result == Ok(source)
            } else {
                *result == Err(*unverified)
            },
    }
}

#[verifier::prophetic]
pub open spec fn decoded_forward_provider_permit_result<Document, Permit, DocumentError, Error, Decode>(
    document: Result<Document, DocumentError>,
    missing: &Error,
    decode: Decode,
    result: &Result<Permit, Error>,
) -> bool
where
    Decode: FnOnce(Document) -> Result<Permit, Error>,
{
    match document {
        Err(_) => *result == Err(*missing),
        Ok(document) => decode.ensures((document,), *result),
    }
}

#[verifier::prophetic]
pub open spec fn forward_provider_permit_result<Permit, Error, Verify>(
    decoded: &Result<Permit, Error>,
    verify: Verify,
    result: &Result<Permit, Error>,
) -> bool
where
    Verify: FnOnce(&Permit) -> Result<(), Error>,
{
    match *decoded {
        Err(error) => *result == Err(error),
        Ok(permit) => exists|checked: Result<(), Error>|
            #[trigger] verify.ensures((&permit,), checked) && match checked {
                Ok(()) => *result == Ok(permit),
                Err(error) => *result == Err(error),
            },
    }
}

#[verifier::prophetic]
pub open spec fn pause_source_questions<'a, Runtime, Home, ValidationError, Read, Validate, Observe>(
    runtime: Option<Runtime>, read_home: Read, validate: Validate, observe: Observe,
) -> bool
where
    Read: FnOnce(()) -> Option<Home>,
    Validate: FnOnce(Home) -> Result<(), ValidationError>,
    Observe: FnOnce((Runtime, Home)) -> RetainedPauseSource<'a>,
{
    runtime matches Some(runtime) ==> {
        &&& one_provider_answer(read_home, ())
        &&& (forall|home: Home| #[trigger] read_home.ensures(((),), Some(home)) ==> {
            &&& one_provider_answer(validate, home)
            &&& (forall|validated: Result<(), ValidationError>|
                #[trigger] validate.ensures((home,), validated) && validated.is_ok()
                    ==> one_provider_answer(observe, (runtime, home)))
        })
    }
}

#[verifier::prophetic]
pub open spec fn pause_provider_source_result<'a, Runtime, Home, ValidationError, Error, Read, Validate, Observe>(
    runtime: Option<Runtime>, requested: &PauseReplayTarget<'a>, conflict: &Error,
    read_home: Read, validate: Validate, observe: Observe, result: &Result<Runtime, Error>,
) -> bool
where
    Read: FnOnce(()) -> Option<Home>,
    Validate: FnOnce(Home) -> Result<(), ValidationError>,
    Observe: FnOnce((Runtime, Home)) -> RetainedPauseSource<'a>,
{
    match runtime {
        None => *result == Err(*conflict),
        Some(runtime) => exists|held: Option<Home>| #[trigger] read_home.ensures(((),), held)
            && match held {
                None => *result == Err(*conflict),
                Some(home) => exists|check: Result<(), ValidationError>|
                    #[trigger] validate.ensures((home,), check) && match check {
                        Err(_) => *result == Err(*conflict),
                        Ok(()) => exists|actual: RetainedPauseSource<'a>|
                            #[trigger] observe.ensures(((runtime, home),), actual)
                            && super::rules::pause_source_authority_rule(&actual, requested, result.is_ok())
                            && match *result {
                                Ok(accepted) => accepted == runtime,
                                Err(error) => error == *conflict,
                            },
                    },
            },
    }
}

pub open spec fn eligible_revive_source(actual: &RetainedReviveSource<'_>, requested: &ReviveAllocation<'_>) -> bool {
    exists|eligible: bool| #[trigger] super::rules::revive_source_authority_rule(actual, requested, eligible)
        && eligible
}

#[verifier::prophetic]
pub open spec fn revive_source_questions<'a, Runtime, Recovery, Home, ValidationError, QuiescenceError, Error, RecoveryRead, HomeRead, Controller, Claim, Observe, Validate, Stop>(
    source: &Result<Runtime, Error>, requested: &ReviveAllocation<'a>,
    read_recovery: RecoveryRead, read_home: HomeRead, read_controller: Controller,
    read_claim: Claim, observe: Observe, validate: Validate, quiescence: Stop,
) -> bool
where
    RecoveryRead: FnOnce(()) -> Option<Recovery>,
    HomeRead: FnOnce(()) -> Option<Home>,
    Controller: FnOnce(Home) -> Option<&'a str>,
    Claim: FnOnce(Home) -> Result<Option<ProviderClaimVersion<'a>>, Error>,
    Observe: FnOnce((Runtime, Recovery, &'a str, ProviderClaimVersion<'a>)) -> RetainedReviveSource<'a>,
    Validate: FnOnce(Recovery) -> Result<(), ValidationError>,
    Stop: FnOnce(()) -> Result<(), QuiescenceError>,
{
    source matches Ok(runtime) ==> {
        &&& one_provider_answer(read_recovery, ())
        &&& (forall|recovery: Recovery| #[trigger] read_recovery.ensures(((),), Some(recovery)) ==> {
            &&& one_provider_answer(read_home, ())
            &&& (forall|home: Home| #[trigger] read_home.ensures(((),), Some(home)) ==> {
                &&& one_provider_answer(read_controller, home)
                &&& (forall|controller: &'a str| #[trigger] read_controller.ensures((home,), Some(controller)) ==> {
                    &&& one_provider_answer(read_claim, home)
                    &&& (forall|claim: ProviderClaimVersion<'a>| #[trigger] read_claim.ensures((home,), Ok(Some(claim))) ==> {
                        let question = (*runtime, recovery, controller, claim);
                        &&& one_provider_answer(observe, question)
                        &&& (forall|actual: RetainedReviveSource<'a>| #[trigger] observe.ensures((question,), actual)
                            && eligible_revive_source(&actual, requested) ==> {
                            &&& one_provider_answer(validate, recovery)
                            &&& (forall|validated: Result<(), ValidationError>|
                                #[trigger] validate.ensures((recovery,), validated) && validated.is_ok()
                                    ==> one_provider_answer(quiescence, ()))
                        })
                    })
                })
            })
        })
    }
}

#[verifier::prophetic]
pub open spec fn revive_home_finality<Recovery, ValidationError, QuiescenceError, Error, Validate, Stop>(
    recovery: Recovery, conflict: &Error, validate: Validate, quiescence: Stop,
    result: &Result<(), Error>,
) -> bool
where
    Validate: FnOnce(Recovery) -> Result<(), ValidationError>,
    Stop: FnOnce(()) -> Result<(), QuiescenceError>,
{
    exists|validation: Result<(), ValidationError>|
        #[trigger] validate.ensures((recovery,), validation) && match validation {
            Err(_) => *result == Err(*conflict),
            Ok(()) => exists|stopped: Result<(), QuiescenceError>|
                #[trigger] quiescence.ensures(((),), stopped)
                && *result == if stopped.is_ok() { Ok(()) } else { Err(*conflict) },
        }
}

#[verifier::prophetic]
pub open spec fn revive_provider_source_result<'a, Runtime, Recovery, Home, ValidationError, QuiescenceError, Error, RecoveryRead, HomeRead, Controller, Claim, Observe, Validate, Stop>(
    source: &Result<Runtime, Error>, requested: &ReviveAllocation<'a>, conflict: &Error,
    read_recovery: RecoveryRead, read_home: HomeRead, read_controller: Controller,
    read_claim: Claim, observe: Observe, validate: Validate, quiescence: Stop,
    result: &Result<(), Error>,
) -> bool
where
    RecoveryRead: FnOnce(()) -> Option<Recovery>,
    HomeRead: FnOnce(()) -> Option<Home>,
    Controller: FnOnce(Home) -> Option<&'a str>,
    Claim: FnOnce(Home) -> Result<Option<ProviderClaimVersion<'a>>, Error>,
    Observe: FnOnce((Runtime, Recovery, &'a str, ProviderClaimVersion<'a>)) -> RetainedReviveSource<'a>,
    Validate: FnOnce(Recovery) -> Result<(), ValidationError>,
    Stop: FnOnce(()) -> Result<(), QuiescenceError>,
{
    match *source {
        Err(error) => *result == Err(error),
        Ok(runtime) => exists|recovered: Option<Recovery>|
            #[trigger] read_recovery.ensures(((),), recovered) && match recovered {
                None => *result == Err(*conflict),
                Some(recovery) => exists|recorded_home: Option<Home>|
                    #[trigger] read_home.ensures(((),), recorded_home) && match recorded_home {
                        None => *result == Err(*conflict),
                        Some(home) => exists|recorded_controller: Option<&'a str>|
                            #[trigger] read_controller.ensures((home,), recorded_controller) && match recorded_controller {
                                None => *result == Err(*conflict),
                                Some(controller) => exists|recorded_claim: Result<Option<ProviderClaimVersion<'a>>, Error>|
                                    #[trigger] read_claim.ensures((home,), recorded_claim) && match recorded_claim {
                                        Err(error) => *result == Err(error),
                                        Ok(None) => *result == Err(*conflict),
                                        Ok(Some(claim)) => exists|actual: RetainedReviveSource<'a>|
                                            #[trigger] observe.ensures(((runtime, recovery, controller, claim),), actual)
                                            && if eligible_revive_source(&actual, requested) {
                                                revive_home_finality(recovery, conflict, validate, quiescence, result)
                                            } else {
                                                *result == Err(*conflict)
                                            },
                                    },
                            },
                    },
            },
    }
}

#[verifier::prophetic]
pub open spec fn settled_rollback_questions<Source, Home, Dispatch, Permit, D, P, Error, Read, DecodeD, DecodeP, Compare>(
    evidence: LossRollbackEvidence<Source, Home, Dispatch, Permit>, unlaunched: Read,
    decode_dispatch: DecodeD, decode_permit: DecodeP, compare: Compare,
) -> bool
where
    Read: FnOnce((Source, Home)) -> Result<bool, Error>,
    DecodeD: FnOnce(Dispatch) -> Result<D, Error>,
    DecodeP: FnOnce(Permit) -> Result<P, Error>,
    Compare: FnOnce((Source, Home, D, P)) -> bool,
{
    &&& (evidence matches LossRollbackEvidence::Unlaunched { source, home }
        ==> one_provider_answer(unlaunched, (source, home)))
    &&& (evidence matches LossRollbackEvidence::Dispatched { source, home, dispatch, permit } ==> {
        &&& one_provider_answer(decode_dispatch, dispatch)
        &&& (forall|decoded: D| #[trigger] decode_dispatch.ensures((dispatch,), Ok(decoded)) ==> {
            &&& one_provider_answer(decode_permit, permit)
            &&& (forall|decoded_permit: P| #[trigger] decode_permit.ensures((permit,), Ok(decoded_permit))
                ==> one_provider_answer(compare, (source, home, decoded, decoded_permit)))
        })
    })
}

#[verifier::prophetic]
pub open spec fn settled_rollback_result<Source, Home, Dispatch, Permit, D, P, Error, Read, DecodeD, DecodeP, Compare>(
    evidence: LossRollbackEvidence<Source, Home, Dispatch, Permit>, unlaunched: Read,
    decode_dispatch: DecodeD, decode_permit: DecodeP, compare: Compare, result: &Result<bool, Error>,
) -> bool
where
    Read: FnOnce((Source, Home)) -> Result<bool, Error>,
    DecodeD: FnOnce(Dispatch) -> Result<D, Error>,
    DecodeP: FnOnce(Permit) -> Result<P, Error>,
    Compare: FnOnce((Source, Home, D, P)) -> bool,
{
    match evidence {
        LossRollbackEvidence::Incomplete => result matches Ok(accepted) && !*accepted,
        LossRollbackEvidence::Unlaunched { source, home } =>
            unlaunched.ensures(((source, home),), *result),
        LossRollbackEvidence::Dispatched { source, home, dispatch, permit } =>
            exists|observed_dispatch: Result<D, Error>|
                #[trigger] decode_dispatch.ensures((dispatch,), observed_dispatch) && match observed_dispatch {
                    Err(error) => *result == Err(error),
                    Ok(dispatch) => exists|observed_permit: Result<P, Error>|
                        #[trigger] decode_permit.ensures((permit,), observed_permit) && match observed_permit {
                            Err(error) => *result == Err(error),
                            Ok(permit) => result matches Ok(accepted)
                                && compare.ensures(((source, home, dispatch, permit),), *accepted),
                        },
                },
    }
}

}
