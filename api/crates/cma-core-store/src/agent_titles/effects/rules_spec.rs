verus! {

pub open spec fn title_shown_ready_rule(effect: Effect, custody: bool, ready: bool) -> bool {
    ready <==> effect is Legacy && custody
}

pub open spec fn title_begin_rule(request: RetainedRequest, begin: TitleBegin) -> bool {
    let repeated = request == RetainedRequest::Retained { same: true, answered: false };
    match begin {
        TitleBegin::Write => request is Ready,
        TitleBegin::Confirm => repeated,
        TitleBegin::Refuse => !(request is Ready) && !repeated,
    }
}

pub open spec fn title_request_open_rule(request: RetainedRequest, own_claim: bool, open: bool) -> bool {
    open <==> own_claim && request == RetainedRequest::Retained { same: true, answered: false }
}

pub open spec fn title_accept_rule(request: RetainedRequest, same_answer: bool, accept: TitleAccept) -> bool {
    match accept {
        TitleAccept::Write => request == RetainedRequest::Retained { same: true, answered: false },
        TitleAccept::Settled(accepted) => {
            &&& request != RetainedRequest::Retained { same: true, answered: false }
            &&& accepted <==> same_answer && request == RetainedRequest::Retained { same: true, answered: true }
        },
    }
}

pub open spec fn title_claim_live_rule(agent: ClaimedAgent, live: bool) -> bool {
    live <==> {
        &&& agent.same_agent && agent.leased
        &&& !agent.deleted
        &&& agent.stored is Some ==> agent.stored->0 is Fallback
    }
}

pub open spec fn title_effect_row_rule<T>(row: Option<T>, found: Result<T, TitleFailure>) -> bool {
    match found {
        Ok(value) => row == Some(value),
        Err(failure) => row is None && failure is NotFound,
    }
}

}
