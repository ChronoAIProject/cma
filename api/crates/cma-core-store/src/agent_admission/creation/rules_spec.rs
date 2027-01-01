verus! {

pub open spec fn agent_creation_claim_rule<'a>(token: Option<&'a str>, operation: Option<&'a str>, claim: Result<Option<(&'a str, &'a str)>, ForeignClaim>) -> bool {
    match claim {
        Ok(None) => token is None,
        Ok(Some((sealed, held))) => operation == Some(sealed) && token == Some(held),
        Err(_) => token is Some && operation is None,
    }
}

pub open spec fn agent_creation_credit_rule<P>(credit: AdmissionCredit<P>, judged: Option<Option<P>>) -> bool {
    match credit {
        AdmissionCredit::Check(preflight) => judged == Some(preflight),
        AdmissionCredit::PinnedCreate => judged is None,
    }
}

pub open spec fn agent_creation_gate_rule(answer: Option<bool>, holds: bool) -> bool {
    holds <==> answer != Some(false)
}

pub open spec fn agent_creation_message_rule(path: AdmissionPath, keeps: bool) -> bool {
    keeps <==> !(path is NonLifecycle)
}

pub open spec fn agent_creation_command_rule(path: AdmissionPath, named: bool, origin: CommandOrigin) -> bool {
    match origin {
        CommandOrigin::Nothing => path is NoFirstMessage,
        CommandOrigin::Named => (path is Trigger || path is Onboarding) && named,
        CommandOrigin::Reserved => path is NonLifecycle,
        CommandOrigin::Unattached => path is Onboarding && !named,
        CommandOrigin::Conflict => path is Trigger && !named,
    }
}

}
