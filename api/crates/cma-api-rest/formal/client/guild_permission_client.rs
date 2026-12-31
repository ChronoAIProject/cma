use cma_api_rest::guild_permission_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_guild_management_path(path: &[u8]) {
    let accepted = guild_management_path(path);
    let ghost root = b"/api/v1/guild-shares"@;
    let ghost boundary = root.len() as int;
    assert(accepted && boundary < path@.len() ==> path@[boundary] == b'/'); // checks guild_management_path_rule with guild_permission_client::check_guild_management_path in guild_share_route_recognizes_only_exact_path_boundaries
    assert(path@ == root ==> accepted) by {
        if path@ == root {
            assert(path@.take(boundary) =~= root);
        }
    }
}

pub fn check_guild_mutation_reply(record: u8, refusal: u16) {
    let replay = guild_mutation_reply(Ok::<_, u16>((record, false)));
    assert(replay == GuildMutationReply::Retained(record)); // checks guild_mutation_reply_rule with guild_permission_client::check_guild_mutation_reply in guild_mutation_preserves_created_and_retained_results
    let created = guild_mutation_reply(Ok::<_, u16>((record, true)));
    let denied = guild_mutation_reply(Err::<(u8, bool), _>(refusal));
    assert(created == GuildMutationReply::Created(record));
    assert(denied == GuildMutationReply::Refused(refusal));
}

pub fn check_guild_next_cursor_index() {
    let overfull = guild_next_cursor_index(3, 2);
    assert(overfull.is_none()); // checks guild_next_cursor_index_rule with guild_permission_client::check_guild_next_cursor_index in guild_page_cursor_uses_the_exact_full_nonempty_page
    let full = guild_next_cursor_index(3, 3);
    let short = guild_next_cursor_index(2, 3);
    let empty = guild_next_cursor_index(0, 0);
    assert(full == Some(2));
    assert(short.is_none());
    assert(empty.is_none());
}

pub fn check_guild_launch_input(key: u8, body: bool, key_error: u16, body_error: u32) {
    let both = guild_launch_input::<u8, bool, _, _>(Err(key_error), Err(body_error));
    assert(both == Err(GuildLaunchInputRefusal::Key(key_error))); // checks guild_launch_input_rule with guild_permission_client::check_guild_launch_input in guild_launch_input_keeps_key_before_body
    let decoded = guild_launch_input(Ok::<_, u16>(key), Ok::<_, u32>(body));
    let rejected = guild_launch_input::<_, bool, u16, _>(Ok(key), Err(body_error));
    assert(decoded == Ok((key, body)));
    assert(rejected == Err(GuildLaunchInputRefusal::Body(body_error)));
}

pub fn check_guild_share_status() {
    use GuildShareRefusal::*;
    let denied = guild_share_status(AccountDeletionInProgress);
    assert(denied == 403); // checks guild_share_status_rule with guild_permission_client::check_guild_share_status in guild_share_refusals_keep_their_public_status
    let missing = guild_share_status(NotFound);
    let malformed = guild_share_status(Invalid);
    let conflict = guild_share_status(VersionConflict);
    let unavailable = guild_share_status(Unavailable);
    assert(missing == 404 && malformed == 400 && conflict == 409 && unavailable == 503);
}

pub fn check_guild_launch_status(share_error: u8) {
    use GuildLaunchRefusal::*;
    let missing = guild_launch_status::<u8>(GrantNotFound);
    assert(missing == Ok(404)); // checks guild_launch_status_rule with guild_permission_client::check_guild_launch_status in guild_launch_refusals_keep_their_public_status
    let delegated = guild_launch_status(Share(share_error));
    let invalid = guild_launch_status::<u8>(Invalid);
    let active = guild_launch_status::<u8>(GrantActive);
    let unavailable = guild_launch_status::<u8>(LimitsUnconfigured);
    assert(delegated == Err(share_error));
    assert(invalid == Ok(422) && active == Ok(409) && unavailable == Ok(503));
}

}
