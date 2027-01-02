verus! {

pub open spec fn submission_paths(path: &str) -> (bool, bool, bool, bool) {
    let create = path@ == "/api/v1/agents"@;
    let profile = path@ == "/api/v1/sandboxes"@;
    let agent = path@ == "/api/v1/agents/{id}/input"@ || path@ == "/api/v2/agents/{agent_id}/responses"@;
    let conversation = path@ == "/api/v1/responses"@ || path@ == "/api/v2/responses"@;
    (create, profile, agent, conversation)
}

pub open spec fn submission_route_rule(reader: bool, path: Option<&str>, result: Submission) -> bool {
    if !reader || path is None {
        result is Unavailable
    } else {
        let (create, profile, agent, conversation) = submission_paths(path.unwrap());
        &&& result is Create <==> create
        &&& result is Profile <==> !create && profile
        &&& result is Agent <==> !create && !profile && agent
        &&& result is Conversation <==> !create && !profile && !agent && conversation
        &&& result is Unknown <==> !create && !profile && !agent && !conversation
    }
}

pub open spec fn review_route_rule(input: ReviewInput, result: ReviewRoute) -> bool {
    match input {
        ReviewInput::Check { owner, reader, target } => {
            let new_key = match target {
                ServiceRequest::Creation { workspace, sandbox } => !workspace && !sandbox,
                _ => target is Profile,
            };
            &&& result is Consult <==> owner && reader && new_key
            &&& result is Skip <==> !owner || !reader || !new_key
        },
        ReviewInput::Selected { count } => {
            &&& result is Defaults <==> count is None || count == Some(0usize)
            &&& result is Selected <==> count is Some && count.unwrap() > 0
        },
    }
}

pub open spec fn consent_response_rule(
    path: &str, conflict: bool, inline: bool, empty: bool, period: bool, content: bool, result: ResponseEdit,
) -> bool {
    let (create, profile, agent, conversation) = submission_paths(path);
    let creation = create || profile;
    let known = creation || agent || conversation;
    match result {
        ResponseEdit::Keep => !inline || !known,
        ResponseEdit::Extend { separator, services, insert_schema } => {
            &&& inline && known
            &&& services <==> conflict && creation
            &&& insert_schema <==> !content
            &&& separator is None <==> empty
            &&& separator is Space <==> !empty && period
            &&& separator is PeriodAndSpace <==> !empty && !period
        },
    }
}

}
