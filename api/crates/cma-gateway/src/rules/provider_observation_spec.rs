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

}
