verus! {

pub open spec fn request_step_rule(event: RequestEvent, result: RequestStep) -> bool {
    match event {
        RequestEvent::Route { method, path, offered, has_id } => {
            let post = method@ =~= "POST"@;
            let create = path@ =~= "/api/v1/agents"@ || path@ =~= "/api/v1/sandboxes"@;
            let message = path@ =~= "/api/v1/agents/{id}/input"@ || path@ =~= "/api/v1/responses"@
                || path@ =~= "/api/v2/responses"@ || path@ =~= "/api/v2/agents/{agent_id}/responses"@;
            let poll = method@ =~= "GET"@ && path@ =~= "/api/v1/agent-lifecycle/{id}"@;
            result == if post && path@ =~= "/api/v1/nyxid-access"@ { RequestStep::Press }
                else if offered && post && create { RequestStep::RouteTo(Operation::Create, false) }
                else if offered && post && message { RequestStep::RouteTo(Operation::Message, false) }
                else if offered && poll { RequestStep::RouteTo(Operation::WaitingRead, has_id) }
                else { RequestStep::Skip }
        }
        RequestEvent::Submission(route) => result == if route.is_some() && !(route.unwrap() is WaitingRead)
            { RequestStep::Proceed } else { RequestStep::Skip },
        RequestEvent::Refused { response, guidance } => result == if response || guidance
            { RequestStep::Proceed } else { RequestStep::Skip },
        RequestEvent::Observe(route, renewal) => result == if route == Some(Operation::Create)
            && renewal == Some(Renewal::Handle) { RequestStep::Proceed } else { RequestStep::Skip },
        RequestEvent::Attach { owner_matches } => result == if owner_matches
            { RequestStep::Proceed } else { RequestStep::Skip },
        RequestEvent::Verified(evidence) => {
            &&& result is Proceed <==> evidence is Active
            &&& result is Skip <==> evidence is Rejected
            &&& result is RetryVerification <==> evidence is Retryable
            &&& result is Unavailable <==> evidence is Unavailable
        }
        RequestEvent::Enter { offered, route } => result == if offered && route.is_some()
            { RequestStep::Proceed } else { RequestStep::Skip },
        RequestEvent::Bearer { token, agent_key, agent_origin, personal } => {
            let agent = agent_key || agent_origin;
            &&& result == RequestStep::As(Caller::Agent) <==> token && agent
            &&& result == RequestStep::As(Caller::Person) <==> token && !agent && personal
            &&& result is Skip <==> !token || (!agent && !personal)
        }
        RequestEvent::Owner { operation, read_failed, verified_owner, request_owner, renewal } => {
            let poll = operation is WaitingRead;
            let renew = !poll && verified_owner && request_owner && renewal is Handle;
            &&& result is Skip <==> read_failed && poll
            &&& result is Propagate <==> read_failed && !poll
            &&& result is Refresh <==> !read_failed && renew
            &&& result is Proceed <==> !read_failed && !renew
        }
        RequestEvent::Refreshed { failed, offered } => {
            &&& result is Unavailable <==> failed
            &&& result is Proceed <==> !failed && offered
            &&& result is Skip <==> !failed && !offered
        }
        RequestEvent::Proxy { working, person, session, turn, waiting, forwarded } => {
            let agent = !working && !person && !waiting;
            &&& result is Skip <==> working || (!person && waiting)
            &&& result == RequestStep::As(Caller::Person) <==> !working && person && (session || turn)
            &&& result == RequestStep::As(Caller::Away) <==> !working && person && !session && !turn
            &&& result is CheckKey <==> agent && forwarded
            &&& result == RequestStep::As(Caller::Agent) <==> agent && !forwarded
        }
        RequestEvent::Key(known) => {
            &&& result is Propagate <==> known.is_none()
            &&& result == RequestStep::As(Caller::OwnKey) <==> known == Some(true)
            &&& result == RequestStep::As(Caller::Agent) <==> known == Some(false)
        }
        RequestEvent::Begin { operation, caller, stored, same_person, has_id } => {
            let eligible = same_person && !(stored is Working) && (caller is Agent || caller is Person);
            let waiting = eligible && caller is Person && operation is WaitingRead && has_id;
            let mark = eligible && !(operation is WaitingRead);
            &&& result is CheckWaiting <==> waiting
            &&& result is ReadMark <==> mark
            &&& result is Skip <==> !waiting && !mark
        }
        RequestEvent::Waiting(evidence) => result == if evidence == Some(true)
            { RequestStep::ReadMark } else { RequestStep::Skip },
        RequestEvent::Mark(operation, state) => {
            &&& result is Closed <==> state is Closed
            &&& result is CheckStanding <==> state is Open
            &&& result is Skip <==> state is Unread && operation is WaitingRead
            &&& result is StandingFailure <==> state is Unread && !(operation is WaitingRead)
        }
        RequestEvent::Standing(operation, state, offered) => {
            &&& result is Closed <==> state is Closed
            &&& result is Fetch <==> state is Open && offered
            &&& result is StandingFailure <==> state is Unread && !(operation is WaitingRead)
            &&& result is Skip <==> (state is Unread && operation is WaitingRead) || (state is Open && !offered)
        }
        RequestEvent::Reply(operation, answer) => match result {
            RequestStep::After(action) => crate::person_access::after_fetch_rule(operation, answer, action),
            _ => false,
        },
        RequestEvent::Published { operation, success, same_handle } => {
            let poll = operation is WaitingRead;
            &&& result == (RequestStep::Adopt { queue: same_handle, replace: !poll }) <==> success
            &&& result is Skip <==> !success && poll
            &&& result is Unavailable <==> !success && !poll
        }
        RequestEvent::Guidance { winner, link } => {
            &&& result is UseWinner <==> winner
            &&& result is NameServices <==> !winner && link
            &&& result is Refuse <==> !winner && !link
        }
        RequestEvent::Retry(seconds) => result == RequestStep::RetryAfter(seconds.unwrap_or(3u64)),
    }
}

pub open spec fn press_action_rule(event: PressEvent, result: PressAction) -> bool {
    match event {
        PressEvent::Headers { unverified, resource, token, verifier, provider, off } => {
            let valid = !unverified && !resource && token && verifier;
            &&& result is Deny <==> !valid
            &&& result is Unavailable <==> valid && (!provider || off)
            &&& result == PressAction::EmptyBody(2) <==> valid && provider && !off
        }
        PressEvent::Body(len) => result == if len == Some(0usize) { PressAction::Verify } else { PressAction::InvalidBody },
        PressEvent::Session(present) => result == if present { PressAction::Verify } else { PressAction::Deny },
        PressEvent::Identity { rejected, verified, person, session } => {
            &&& result is Deny <==> rejected || (verified && (!person || !session))
            &&& result is Unavailable <==> !rejected && !verified
            &&& result is Check <==> !rejected && verified && person && session
        }
        PressEvent::Standing(state) => {
            &&& result is Check <==> state is Open
            &&& result is Unavailable <==> state is Unread
            &&& result is Closed <==> state is Closed
        }
        PressEvent::Row { failed, same_owner, valid } => result == if !failed && same_owner && valid
            { PressAction::Check } else { PressAction::Unavailable },
        PressEvent::Access { off, working, renewable, attempted } => {
            let first = renewable && !attempted;
            &&& result is Unavailable <==> off
            &&& result is Renew <==> !off && first
            &&& result is Wake <==> !off && working && attempted
            &&& result is VerifyLive <==> !off && working && !attempted && !renewable
            &&& result is CheckProof <==> !off && !first && !working
        }
        PressEvent::Live(proved) => result == if proved { PressAction::Wake } else { PressAction::Unavailable },
        PressEvent::Proof(live) => result == if live { PressAction::Mark } else { PressAction::Deny },
        PressEvent::Reply { present, answer, retry } => {
            let closed = answer is AccountClosed;
            let denied = answer is PersonNeeded || answer is ConsentNeeded;
            &&& result is Publish <==> present
            &&& result is Closed <==> !present && closed
            &&& result is AccessRequired <==> !present && denied
            &&& result == PressAction::Retry(retry.unwrap_or(3u64)) <==> !present && !closed && !denied
        }
        PressEvent::Published { usable, same_handle } => {
            &&& result is Unavailable <==> !usable
            &&& result is QueueRenewal <==> usable && same_handle
            &&& result is Wake <==> usable && !same_handle
        }
        PressEvent::Dispatch(ready) => result == if ready { PressAction::Attach } else { PressAction::ReturnRefusal },
    }
}

}
