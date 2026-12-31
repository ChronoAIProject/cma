verus! {

pub open spec fn input_receipt_credential_rule<Time>(source: &CredentialSource<Time>) -> bool {
    source is Independent
}

pub open spec fn command_admission_credential_rule<Time>(source: &CredentialSource<Time>) -> CommandAdmissionRoute {
    if source is RequestBoundRead {
        CommandAdmissionRoute::RefuseReadCredential
    } else if source is IdentityProxy {
        CommandAdmissionRoute::IdentityProxy
    } else if source is Binding {
        CommandAdmissionRoute::Binding
    } else if source is Independent {
        CommandAdmissionRoute::Independent
    } else {
        CommandAdmissionRoute::VerifyPrincipal
    }
}

pub open spec fn command_receipt_credential_rule<Time>(source: &CredentialSource<Time>) -> CommandReceiptRoute {
    if source is Independent {
        CommandReceiptRoute::Independent
    } else if source is Delegated {
        CommandReceiptRoute::Delegated
    } else if source is Retained {
        CommandReceiptRoute::Retained
    } else {
        CommandReceiptRoute::Refuse
    }
}

pub open spec fn command_actor_custody_rule(
    actor: &ResourceActor,
    authority: Seq<u8>,
    result: CommandActorRoute<'_>,
) -> bool {
    let proxy = seq![b'n', b'y', b'x', b'i', b'd', b'-', b'p', b'r', b'o', b'x', b'y', b':'];
    let api = seq![b'a', b'p', b'i', b':'];
    match actor {
        ResourceActor::Api { subject, delegation_id: Some(grant) } =>
            result matches CommandActorRoute::Delegated(s, g) && s == subject && g@ == grant@,
        ResourceActor::Api { subject, delegation_id: None } =>
            (result == CommandActorRoute::Api(subject)
                <==> !proxy.is_prefix_of(authority) && api.is_prefix_of(authority))
            && (result == CommandActorRoute::Proxy(subject) <==> proxy.is_prefix_of(authority))
            && (result == CommandActorRoute::Personal(subject)
                <==> !proxy.is_prefix_of(authority) && !api.is_prefix_of(authority)),
        ResourceActor::Human { subject } =>
            result == (if proxy.is_prefix_of(authority) || api.is_prefix_of(authority) {
                CommandActorRoute::Refuse
            } else {
                CommandActorRoute::Personal(subject)
            }),
        ResourceActor::Trigger { .. } | ResourceActor::Channel { .. } =>
            result is Refuse,
    }
}

pub open spec fn command_actor_plan_rule(
    actor: &ResourceActor,
    authority: Seq<u8>,
    check_account: bool,
    result: CommandActorPlan<'_>,
) -> bool {
    &&& result.standing_subject == (if check_account {
        cma_types::resource_access::ordinary_subject_spec(actor)
    } else {
        None
    })
    &&& command_actor_custody_rule(actor, authority, result.custody)
}

pub open spec fn human_command_attempt_rule<Output, Successor>(
    attempt: u8,
    observed: HumanCommandAttempt<Output, Successor>,
    result: HumanCommandDecision<Output, Successor>,
) -> bool {
    match result {
        HumanCommandDecision::Return(output) =>
            observed matches HumanCommandAttempt::Verified { output: original, remaining_nanos: Some(nanos) }
                && output == original && nanos > 0,
        HumanCommandDecision::Retry(successor) =>
            attempt == 0 && observed == HumanCommandAttempt::Rotated(successor),
        HumanCommandDecision::Revoked => observed is Revoked,
        HumanCommandDecision::Unavailable =>
            observed is Unavailable || (observed is Rotated && attempt > 0)
                || (observed matches HumanCommandAttempt::Verified { remaining_nanos, .. }
                    && (remaining_nanos is None || remaining_nanos == Some(0))),
    }
}

pub open spec fn retained_human_subject_rule<Subject, Error>(
    observed: Result<Option<Subject>, Error>,
    result: RetainedSubjectRead<Subject>,
) -> bool {
    match result {
        RetainedSubjectRead::Present(subject) => observed == Ok(Some(subject)),
        RetainedSubjectRead::Revoked => observed == Ok(None),
        RetainedSubjectRead::Unavailable => observed is Err,
    }
}

pub open spec fn human_request_custody_rule(
    observed_subject: &str,
    retained_subject: &str,
    observed_token: Option<&str>,
    retained_token: &str,
) -> bool {
    observed_subject@ == retained_subject@
        && (observed_token matches Some(token) && token@ == retained_token@)
}

pub open spec fn owner_service_actor_rule(actor: &ResourceActor, caller: &SubjectId) -> bool {
    ||| actor matches ResourceActor::Human { subject } && subject.0@ == caller.0@
    ||| actor matches ResourceActor::Api { subject, delegation_id: None } && subject.0@ == caller.0@
}

pub open spec fn owner_service_custody_rule<Time>(
    source: &CredentialSource<Time>,
    result: OwnerServiceCustody,
) -> bool {
    &&& (result is RetainedPersonal) <==> (source is Retained)
    &&& (result is Independent) <==> (source matches CredentialSource::Independent { expires_at: Some(_) })
}

pub open spec fn owner_service_credential_rule(
    observed: Option<&CredentialContext>,
    expected: &CredentialContext,
) -> bool {
    observed matches Some(actual)
        && actual.issuer@ == expected.issuer@
        && actual.subject.0@ == expected.subject.0@
        && actual.credential_id@ == expected.credential_id@
}

pub open spec fn owner_service_authority_rule(original: &str, result: String) -> bool {
    result@ == "owner-"@ + original@
}

}
