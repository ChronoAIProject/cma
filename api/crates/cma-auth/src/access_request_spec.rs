verus! {

pub open spec fn request_step_rule(event: RequestEvent, result: RequestStep) -> bool {
    match event {
        RequestEvent::Route { method, path, offered, has_id } => {
            let post = method@ =~= "POST"@;
            let create = path@ =~= "/api/v1/agents"@ || path@ =~= "/api/v1/sandboxes"@;
            let message = path@ =~= "/api/v1/agents/{id}/input"@ || path@ =~= "/api/v1/responses"@
                || path@ =~= "/api/v2/responses"@ || path@ =~= "/api/v2/agents/{agent_id}/responses"@;
            let poll = method@ =~= "GET"@ && path@ =~= "/api/v1/agent-lifecycle/{id}"@;
            if post && path@ =~= "/api/v1/nyxid-access"@ {
                result is Press
            } else if offered && post && (create || message) {
                result matches RequestStep::RouteTo(operation, retain)
                    && !retain && operation == if create { Operation::Create } else { Operation::Message }
            } else if offered && poll {
                result == RequestStep::RouteTo(Operation::WaitingRead, has_id)
            } else {
                result is Skip
            }
        }
        RequestEvent::Submission(route) => result == if route.is_some() && !(route.unwrap() is WaitingRead)
            { RequestStep::Proceed } else { RequestStep::Skip },
        RequestEvent::Refused { response, guidance } => result == if response || guidance
            { RequestStep::Proceed } else { RequestStep::Skip },
        RequestEvent::Observe(route, renewal) => result == if route == Some(Operation::Create)
            && renewal == Some(Renewal::Handle) { RequestStep::Proceed } else { RequestStep::Skip },
        RequestEvent::Attach { owner, resolved } => result == if owner.is_some() && owner.unwrap()@ =~= resolved@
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
            let check = token && !agent;
            &&& result == RequestStep::As(Caller::Agent) <==> token && agent
            &&& result is CheckPersonal <==> check && personal.is_none()
            &&& result == RequestStep::As(Caller::Person) <==> check && personal.is_some() && personal.unwrap()
            &&& result is Skip <==> !token || (check && personal.is_some() && !personal.unwrap())
        }
        RequestEvent::Owner { operation, read_failed, verified, requested, row_subject, renewal } => {
            let poll = operation is WaitingRead;
            let renew = !poll && row_subject.is_some() && row_subject.unwrap()@ =~= verified@
                && requested@ =~= verified@ && renewal == Some(Renewal::Handle);
            &&& result is Skip <==> read_failed && poll
            &&& result is Propagate <==> read_failed && !poll
            &&& result is Refresh <==> !read_failed && renew
            &&& result is ReadOffer <==> !read_failed && !renew
        }
        RequestEvent::Refreshed(success) => result == if success
            { RequestStep::ReadOffer } else { RequestStep::Unavailable },
        RequestEvent::Proxy { stored, person, session, turn, waiting, forwarded } => {
            let working = stored is Working;
            let agent = !working && !person && !waiting;
            &&& result is Skip <==> working || (!person && waiting)
            &&& result == RequestStep::As(Caller::Person) <==> !working && person && (session || turn)
            &&& result == RequestStep::As(Caller::Away) <==> !working && person && !session && !turn
            &&& result is CheckKey <==> agent && forwarded
            &&& result == RequestStep::As(Caller::Agent) <==> agent && !forwarded
        }
        RequestEvent::Key(known) => {
            &&& result is Propagate <==> known.is_none()
            &&& result == RequestStep::As(Caller::OwnKey) <==> known.is_some() && known.unwrap()
            &&& result == RequestStep::As(Caller::Agent) <==> known.is_some() && !known.unwrap()
        }
        RequestEvent::Begin { operation, caller, stored, verified, requested, row_subject, has_id } => {
            let same_person = verified@ =~= requested@ && (row_subject.is_none() || row_subject.unwrap()@ =~= requested@);
            let eligible = same_person && !(stored is Working) && (caller is Agent || caller is Person);
            let waiting = eligible && caller is Person && operation is WaitingRead && has_id;
            let mark = eligible && !(operation is WaitingRead);
            &&& result is CheckWaiting <==> waiting
            &&& result is ReadMark <==> mark
            &&& result is Skip <==> !waiting && !mark
        }
        RequestEvent::Waiting(evidence) => result == if evidence.is_some() && evidence.unwrap()
            { RequestStep::ReadMark } else { RequestStep::Skip },
        RequestEvent::Mark(operation, state) => {
            &&& result is Closed <==> state is Closed
            &&& result is CheckStanding <==> state is Open
            &&& result is Skip <==> state is Unread && operation is WaitingRead
            &&& result is StandingFailure <==> state is Unread && !(operation is WaitingRead)
        }
        RequestEvent::Standing(operation, state) => {
            &&& result is Closed <==> state is Closed
            &&& result is ReadOffer <==> state is Open
            &&& result is StandingFailure <==> state is Unread && !(operation is WaitingRead)
            &&& result is Skip <==> state is Unread && operation is WaitingRead
        }
        RequestEvent::Offered(offered) => result == if offered { RequestStep::Fetch } else { RequestStep::Skip },
        RequestEvent::Reply(operation, answer) => result matches RequestStep::After(action)
            && crate::person_access::after_fetch_rule(operation, answer, action),
        RequestEvent::Published { operation, success, same_handle } => {
            let poll = operation is WaitingRead;
            &&& result == (RequestStep::Adopt { queue: same_handle, replace: !poll }) <==> success
            &&& result is Skip <==> !success && poll
            &&& result is Unavailable <==> !success && !poll
        }
        RequestEvent::Guidance { operation, winner, link } => {
            let poll = operation is WaitingRead;
            &&& result is Skip <==> poll
            &&& result is UseWinner <==> !poll && winner
            &&& result is NameServices <==> !poll && !winner && link
            &&& result is Refuse <==> !poll && !winner && !link
        }
        RequestEvent::Retry(seconds) => result == RequestStep::RetryAfter(seconds.unwrap_or(3u64)),
    }
}

pub open spec fn press_action_rule(event: PressEvent, result: PressAction) -> bool {
    match event {
        PressEvent::Headers { proof_required, identity, resource } => {
            let valid = !proof_required && identity && !resource;
            &&& result is Deny <==> !valid
            &&& result is ReadCredential <==> valid
        }
        PressEvent::Credential { token, verifier } => result == if token && verifier
            { PressAction::CheckProvider } else { PressAction::Deny },
        PressEvent::Provider(provider) => result == if provider
            { PressAction::ReadOffer } else { PressAction::Unavailable },
        PressEvent::Off(off) => result == if off { PressAction::Unavailable } else { PressAction::EmptyBody(2) },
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
        PressEvent::Row { failed, owner, subject, valid } => result == if !failed
            && (subject.is_none() || (subject.unwrap()@ =~= owner@ && valid))
            { PressAction::Check } else { PressAction::Unavailable },
        PressEvent::Access { off, token, renewal, attempted } => {
            let working = token.is_some() && token.unwrap().0 && token.unwrap().1;
            let renewable = renewal.is_some() && !(renewal.unwrap() is Absent);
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
        PressEvent::Published { token, same_handle } => {
            let usable = token.is_some() && token.unwrap().0 && token.unwrap().1;
            &&& result is Unavailable <==> !usable
            &&& result is QueueRenewal <==> usable && same_handle
            &&& result is Wake <==> usable && !same_handle
        }
        PressEvent::Dispatch(ready) => result == if ready { PressAction::Attach } else { PressAction::ReturnRefusal },
    }
}

pub open spec fn waiting_evidence_rule(
    id: &str, owner: &str, status: &str, service: &str, row: Option<WaitingRow>, result: bool,
) -> bool {
    match row {
        None => !result,
        Some(r) => match r.connection {
            None => !result,
            Some(c) => {
                let target = r.id@ == id@ && r.status@ == status@
                    && c.services@.len() == 1 && c.services@[0]@ == service@
                    && !c.repository_access && !c.repository_scope_repair;
                &&& result ==> target && r.owner@ == owner@
                &&& target && r.owner@ == owner@ ==> result
            },
        },
    }
}
}
