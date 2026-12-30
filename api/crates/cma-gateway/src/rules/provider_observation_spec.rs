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

pub open spec fn active_for_bot(route: Route, bot: &str) -> bool {
    route.is_active && match route.channel_bot_id {
        Some(id) => id@ == bot@,
        None => false,
    }
}

pub open spec fn active_route_exists_rule(routes: Seq<Route>, bot: &str, result: bool) -> bool {
    result == (exists |i: int| 0 <= i < routes.len() && active_for_bot(routes[i], bot))
}

pub open spec fn route_key_update_rule(
    routes: Seq<Route>, requested: &str, bot: &str, owned: Seq<String>, result: RouteKeyUpdate,
) -> bool {
    if result is Missing {
        forall |i: int| 0 <= i < routes.len() ==> routes[i].id@ != requested@
    } else {
        exists |i: int| 0 <= i < routes.len() && routes[i].id@ == requested@
            && (forall |j: int| 0 <= j < i ==> routes[j].id@ != requested@)
            && observed_route_rule(&routes[i], bot, owned, result is Allowed)
    }
}

pub open spec fn route_key_in_use_rule(routes: Seq<Route>, key: &str, result: bool) -> bool {
    result == (exists |i: int| 0 <= i < routes.len() && routes[i].agent_api_key_id@ == key@)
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

pub open spec fn route_uses_held_key(route: Route, owned: Seq<String>) -> bool {
    exists |i: int| 0 <= i < owned.len() && owned[i]@ == route.agent_api_key_id@
}

pub open spec fn held_route_indices(routes: Seq<Route>, owned: Seq<String>, count: nat) -> Seq<usize>
    decreases count
{
    if count == 0 {
        Seq::empty()
    } else {
        let last = (count - 1) as int;
        let earlier = held_route_indices(routes, owned, last as nat);
        earlier + if route_uses_held_key(routes[last], owned) {
            seq![last as usize]
        } else {
            Seq::empty()
        }
    }
}

pub open spec fn route_deletion_rule(
    routes: Seq<Route>, bot: &str, owned: Seq<String>, result: Option<Vec<usize>>,
) -> bool {
    let complete_authority = forall |i: int| 0 <= i < routes.len() && route_uses_held_key(routes[i], owned)
        ==> observed_route_rule(&routes[i], bot, owned, true);
    match result {
        None => !complete_authority,
        Some(selected) => complete_authority
            && selected@ == held_route_indices(routes, owned, routes.len()),
    }
}

}
