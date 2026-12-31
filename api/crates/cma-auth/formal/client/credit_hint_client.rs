use cma_auth::credit_hint_rules::{credit_hint_episode, credit_hint_revision, install_credit_hint_routes};
use vstd::prelude::*;

verus! {

pub fn check_credit_hint_revision(
    service: &str,
    configured_service: &str,
    owner: &[u8],
    revision: i64,
    spelling: Option<(&str, &str)>,
) {
    let result = credit_hint_revision(service, configured_service, owner, revision, spelling);
    let ghost bytes = owner@.len();
    let ghost canonical = match spelling {
        Some((input, decimal)) => input@ == decimal@,
        None => true,
    };
    assert(result.is_some() == (service@ == configured_service@ && bytes != 0 && bytes < 129 && revision >= 1 && canonical)); // checks credit_hint_revision_rule with credit_hint_client::check_credit_hint_revision in credit_hint::standing_hint_keeps_only_the_configured_service_and_positive_canonical_revision
    assert(result.is_some() ==> result.unwrap() as int == revision as int);
}

pub fn check_credit_hint_episode(
    revision: u64,
    episode: u64,
    input: &str,
    canonical: &str,
) {
    let result = credit_hint_episode(revision, episode, input, canonical);
    let ghost accepted = episode != 0 && revision >= episode && input@ == canonical@;
    assert(result == if accepted { Some(episode) } else { None }); // checks credit_hint_episode_rule with credit_hint_client::check_credit_hint_episode in credit_hint::advisory_episode_keeps_exactly_the_canonical_in_range_revision
}

pub fn check_credit_hint_routes<G, C>(
    guild: Option<G>,
    credit: Option<C>,
    supplied: C,
    enabled: bool,
) {
    let mut guild = guild;
    let mut credit = credit;
    let ghost original_guild = guild;
    let ghost original_credit_route = supplied;
    install_credit_hint_routes(&mut guild, &mut credit, supplied, enabled);
    assert(credit == Some(original_credit_route) && guild == if enabled { original_guild } else { None }); // checks credit_hint_routes_rule with credit_hint_client::check_credit_hint_routes in credit_hint::credit_route_keeps_the_supplied_payload_and_the_guild_setting
}

}
