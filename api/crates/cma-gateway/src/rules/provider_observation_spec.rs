verus! {

pub open spec fn held_key(keys: Seq<String>, requested: &str) -> bool {
    exists |index: int| 0 <= index < keys.len() && keys[index]@ == requested@
}

pub open spec fn supported_platform(platform: Seq<char>) -> bool {
    set!["telegram"@, "telegram-new"@].contains(platform)
}

pub open spec fn observed_bot_rule(body: &ChannelBot, bot: &str, owner: &str, result: bool) -> bool {
    result == (body.is_active && supported_platform(body.platform@)
        && (body.id@, body.user_id@) == (bot@, owner@))
}

pub open spec fn observed_route_rule(
    body: &Route, bot_id: &str, held: Seq<String>, result: bool,
) -> bool {
    let bot = match body.channel_bot_id {
        Some(id) => id@ == bot_id@,
        None => false,
    };
    result == (bot && supported_platform(body.platform@) && body.default_agent
        && body.platform_conversation_id@ == "*"@
        && (exists |i: int| 0 <= i < held.len() && held[i]@ == body.agent_api_key_id@))
}

pub open spec fn route_refusal(
    route: Route, expected: &str, bot: &str, owned: Seq<String>,
) -> Option<ActiveRoute> {
    let associated = match route.channel_bot_id { Some(id) => id@ == bot@, None => false };
    let holds = exists |i: int| 0 <= i < owned.len() && owned[i]@ == route.agent_api_key_id@;
    if route.id@ == expected@ {
        if !observed_route_rule(&route, bot, owned, true) {
            Some(ActiveRoute::Invalid)
        } else if !route.is_active {
            Some(ActiveRoute::Inactive)
        } else {
            None
        }
    } else if holds || associated {
        Some(ActiveRoute::Foreign)
    } else {
        None
    }
}

pub open spec fn last_matching_route(
    routes: Seq<Route>, end: int, expected: &str, found: Option<usize>,
) -> bool {
    match found {
        None => forall |i: int| 0 <= i < end ==> routes[i].id@ != expected@,
        Some(i) => 0 <= i < end && routes[i as int].id@ == expected@
            && forall |j: int| i < j < end ==> routes[j].id@ != expected@,
    }
}

pub open spec fn active_route_rule(
    routes: Seq<Route>, expected: &str, bot: &str, owned: Seq<String>, result: ActiveRoute,
) -> bool {
    let first_refusal = exists |i: int| 0 <= i < routes.len()
        && route_refusal(routes[i], expected, bot, owned) == Some(result)
        && forall |j: int| 0 <= j < i ==> route_refusal(routes[j], expected, bot, owned).is_none();
    let clean = forall |i: int| 0 <= i < routes.len() ==> route_refusal(routes[i], expected, bot, owned).is_none();
    let selected = match result {
        ActiveRoute::Retained(index) => last_matching_route(routes, routes.len() as int, expected, Some(index)),
        ActiveRoute::Absent => last_matching_route(routes, routes.len() as int, expected, None),
        _ => false,
    };
    first_refusal || (clean && selected)
}

}
