verus! {

pub open spec fn route_template_byte(byte: u8) -> bool {
    b'A' <= byte <= b'Z' || b'a' <= byte <= b'z' || b'0' <= byte <= b'9'
        || byte == b'{' || byte == b'}' || byte == b'*' || byte == b'.'
        || byte == b'-' || byte == b'_' || byte == b'/'
}

pub open spec fn route_template_rule(route: Seq<u8>) -> bool {
    route.len() > 0 && route[0] == b'/'
        && forall|i: int| 0 <= i < route.len() ==> route_template_byte(#[trigger] route[i])
}

pub open spec fn request_activity_rule(facts: RequestActivity, plan: RequestActivityPlan) -> bool {
    let owner = facts.actor.is_some() && facts.expected_actor.is_some()
        && facts.actor.unwrap()@ == facts.expected_actor.unwrap()@;
    let methods = set!["GET"@, "HEAD"@, "POST"@, "PUT"@, "PATCH"@, "DELETE"@];
    let channels = set!["web"@, "api"@, "cli"@, "sdk"@, "service"@, "unknown"@];
    let method = facts.method.is_some() && methods.contains(facts.method.unwrap()@);
    let visible_status = facts.status.is_some() && 100 <= facts.status.unwrap() <= 599;
    let domain_code = facts.outcome_code.is_some()
        && facts.outcome_code.unwrap()@ != facts.unconfirmed_code@;
    &&& ((plan is RefuseActor) <==> !owner)
    &&& ((plan is ScrubAndRefuseMethod) <==> owner && !method)
    &&& match plan {
        RequestActivityPlan::ScrubAndPublish { keep_route, keep_channel, status, outcome } => {
            &&& (keep_route <==> facts.route.is_some()
                && route_template_rule(facts.route.unwrap()@))
            &&& (keep_channel <==> facts.channel.is_some() && channels.contains(facts.channel.unwrap()@))
            &&& (status.is_some() <==> visible_status)
            &&& (visible_status ==> status == facts.status)
            &&& ((outcome is Keep) <==> !domain_code)
            &&& ((outcome is Unconfirmed) <==> domain_code && !visible_status)
            &&& (domain_code && visible_status ==> outcome == OutcomeCodeEdit::Status(facts.status.unwrap()))
        }
        _ => true,
    }
}

}
