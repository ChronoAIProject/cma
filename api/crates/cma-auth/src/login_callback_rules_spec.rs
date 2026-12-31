use cma_types::resource_access::has_non_whitespace;

verus! {

pub open spec fn login_callback_code_rule(
    error: Option<&str>, code: Option<&str>, result: CallbackCode,
) -> bool {
    match result {
        CallbackCode::Cancelled => error is Some,
        CallbackCode::Missing => error is None
            && !(code matches Some(original) && has_non_whitespace(original@)),
        CallbackCode::Exchange(selected) => error is None
            && (code matches Some(original) && has_non_whitespace(original@)
                && selected@ == original@),
    }
}


pub open spec fn login_callback_entry_rule(
    provider: bool, state: Option<&str>, result: CallbackEntry,
) -> bool {
    match result {
        CallbackEntry::Redirect => !provider,
        CallbackEntry::MissingState => provider && state is None,
        CallbackEntry::ReadBinding(observed) => provider
            && (state matches Some(original) && observed@ == original@),
    }
}

pub open spec fn login_callback_custody_rule(
    remaining: Option<u128>, reserved: bool, result: CallbackCustody,
) -> bool {
    let live = remaining is Some && remaining->Some_0 > 0;
    &&& result is Expired <==> !live
    &&& result is Continue <==> live && reserved
    &&& result is Reserve <==> live && !reserved
}

pub open spec fn login_callback_write_rule<E>(
    write: Result<bool, E>, result: CallbackWrite<E>,
) -> bool {
    &&& result is Committed <==> write == Ok(true)
    &&& result is Superseded <==> write == Ok(false)
    &&& result matches CallbackWrite::Failed(error) ==> write == Err(error)
}

pub open spec fn login_callback_cleanup_rule(
    set_cookie: bool, silent: bool, redirect: bool, result: CallbackCleanup,
) -> bool {
    &&& !result.revoke_binding <==> set_cookie
    &&& !result.replace_with_return_redirect <==> !silent || redirect
}

pub open spec fn login_callback_lifetime_rule(seconds: Option<u64>, result: u64) -> bool {
    &&& result <= 86400
    &&& seconds is None ==> result == 900
    &&& seconds matches Some(requested) ==> result <= requested
        && (result == requested || result == 86400)
}

pub open spec fn login_callback_explicit_start_rule<T>(
    silent: bool, started: Option<T>, result: ExplicitStart<T>,
) -> bool {
    &&& result is Silent <==> silent
    &&& result is FromExpiry <==> !silent && started is None
    &&& result matches ExplicitStart::Stored(value) ==> started == Some(value)
}


pub open spec fn login_callback_silent_rule(
    error: Option<&str>, signed_out: bool, reviewed: bool, result: SilentCallback,
) -> bool {
    let consent = error is Some && error->Some_0@ == "consent_required"@ && !signed_out && !reviewed;
    &&& result is Consent <==> consent
    &&& result is Continue <==> error is None && !signed_out
    &&& result is Return <==> !consent && (error is Some || signed_out)
}

pub open spec fn login_callback_silent_state_rule(state: Seq<u8>, result: bool) -> bool {
    result == (state.len() >= 2 && state[0] == b's' && state[1] == b'.')
}

pub open spec fn login_callback_target_rule(target: Option<&str>, result: &str) -> bool {
    &&& target matches Some(original) ==> result@ == original@
    &&& target is None ==> result@ == "/"@
}


pub open spec fn login_callback_consumed_rule<T, E>(
    consumed: Result<Option<(T, bool)>, E>, actor_route: bool, result: ConsumedAttempt<T, E>,
) -> bool {
    match result {
        ConsumedAttempt::Use(attempt) => consumed == Ok(Some((attempt, false)))
            || (actor_route && consumed == Ok(Some((attempt, true)))),
        ConsumedAttempt::RefuseScope(attempt) => !actor_route
            && consumed == Ok(Some((attempt, true))),
        ConsumedAttempt::Missing => consumed == Ok(None),
        ConsumedAttempt::StoreError(error) => consumed == Err(error),
    }
}


pub open spec fn login_callback_registration_rule<E>(
    admission: Result<RegistrationDecision, E>, outcome: CallbackRegistration<E>,
) -> bool {
    &&& outcome is Proceed <==> admission == Ok(RegistrationDecision::Admitted)
        || admission == Ok(RegistrationDecision::Existing)
    &&& outcome is Closed <==> admission == Ok(RegistrationDecision::Closed)
    &&& outcome matches CallbackRegistration::Failed(error) ==> admission == Err(error)
}


pub open spec fn login_callback_release_rule<T, E>(
    completion: Result<(), E>, target: Option<&str>, explicit_start: Option<T>,
    release: Option<(&str, Option<T>)>,
) -> bool {
    match release {
        None => completion is Err,
        Some((destination, started_at)) => {
            &&& completion is Ok
            &&& started_at == explicit_start
            &&& (match target {
                Some(original) => destination@ == original@,
                None => destination@ == "/"@,
            })
        },
    }
}

pub open spec fn login_callback_token_rule<E>(
    decoded: Result<CallbackToken, E>, selected: Option<CallbackToken>,
) -> bool {
    match selected {
        Some(token) => decoded == Ok(token)
            && cma_types::resource_access::has_non_whitespace(token.access_token@),
        None => match decoded {
            Ok(token) => !cma_types::resource_access::has_non_whitespace(token.access_token@),
            Err(_) => true,
        },
    }
}

pub open spec fn login_callback_persistence_rule<E>(
    stage: CallbackPersistenceStage, write: Result<(), E>,
    refusal: Option<CallbackPersistenceRefusal<E>>,
) -> bool {
    match refusal {
        None => write is Ok,
        Some(CallbackPersistenceRefusal::AuditUnavailable) => stage is Audit && write is Err,
        Some(CallbackPersistenceRefusal::SubjectWriteFailed(error)) =>
            stage is Subject && write == Err(error),
    }
}

pub open spec fn callback_provider_code_rule(stage: CallbackProviderStage, code: &str) -> bool {
    &&& (stage is Discovery) == (code@ == "identity_discovery_failed"@)
    &&& (stage is Exchange) == (code@ == "identity_token_exchange_failed"@)
    &&& (stage is Identity) == (code@ == "identity_resolution_failed"@)
}

pub open spec fn callback_provider_read_rule<T, E>(
    stage: CallbackProviderStage, observed: Result<T, E>, result: Result<T, (&str, E)>,
) -> bool {
    match result {
        Ok(value) => observed == Ok(value),
        Err((code, error)) => observed == Err(error) && callback_provider_code_rule(stage, code),
    }
}

pub open spec fn callback_start_observation_rule<T>(
    plan: ExplicitStart<T>, derived: Option<T>, epoch: T, start: Option<T>,
) -> bool {
    &&& (start is None) == (plan is Silent)
    &&& (plan matches ExplicitStart::Stored(time) ==> start == Some(time))
    &&& (plan is FromExpiry) ==> start == Some(match derived {
        Some(time) => time,
        None => epoch,
    })
}

}
