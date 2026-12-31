verus! {

pub open spec fn credit_hint_revision_rule(
    service: &str,
    configured_service: &str,
    owner: &[u8],
    revision: i64,
    spelling: Option<(&str, &str)>,
    result: Option<u64>,
) -> bool {
    let valid = service@ == configured_service@
        && 0 < owner@.len() <= 128
        && revision > 0
        && match spelling {
            None => true,
            Some((received, canonical)) => received@ == canonical@,
        };
    &&& (result.is_some() <==> valid)
    &&& (result.is_some() ==> result.unwrap() as int == revision as int)
}

pub open spec fn credit_hint_episode_rule(
    revision: u64,
    episode: u64,
    received: &str,
    canonical: &str,
    result: Option<u64>,
) -> bool {
    result == if 0 < episode <= revision && received@ == canonical@ { Some(episode) } else { None }
}

pub open spec fn credit_hint_routes_rule<GuildSink, CreditRoute>(
    original_guild: Option<GuildSink>,
    guild: Option<GuildSink>,
    credit: Option<CreditRoute>,
    supplied: CreditRoute,
    guild_notices_enabled: bool,
) -> bool {
    &&& credit == Some(supplied)
    &&& guild == if guild_notices_enabled { original_guild } else { None }
}

}
