//! Permission and response decisions at the Guild management boundary.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("guild_permission_rules_spec.rs");

/// Classify the exact Guild management path and slash-delimited descendants.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_management_path_rule(path@, result)))]
pub fn guild_management_path(path: &[u8]) -> bool {
    let root: &[u8] = b"/api/v1/guild-shares";
    if path.len() < root.len() || !crate::entity_tag_equal(&path[..root.len()], root) {
        return false;
    }
    path.len() == root.len() || path[root.len()] == b'/'
}

/// Preserve the actual service record and whether it was newly created.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GuildMutationReply<T, E> {
    Created(T),
    Retained(T),
    Refused(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_mutation_reply_rule(outcome, result)))]
pub fn guild_mutation_reply<T, E>(outcome: Result<(T, bool), E>) -> GuildMutationReply<T, E> {
    match outcome {
        Ok((record, true)) => GuildMutationReply::Created(record),
        Ok((record, false)) => GuildMutationReply::Retained(record),
        Err(error) => GuildMutationReply::Refused(error),
    }
}

/// Select the last returned row only for a full, nonempty page.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_next_cursor_index_rule(row_count, limit, result)))]
pub fn guild_next_cursor_index(row_count: usize, limit: usize) -> Option<usize> {
    if row_count == limit && row_count != 0 {
        Some(row_count - 1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GuildLaunchInputRefusal<KE, BE> {
    Key(KE),
    Body(BE),
}

/// Select the original key refusal before considering the decoded body.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_launch_input_rule(key, body, result)))]
pub fn guild_launch_input<K, B, KE, BE>(
    key: Result<K, KE>,
    body: Result<B, BE>,
) -> Result<(K, B), GuildLaunchInputRefusal<KE, BE>> {
    let key = match key {
        Ok(key) => key,
        Err(error) => return Err(GuildLaunchInputRefusal::Key(error)),
    };
    match body {
        Ok(body) => Ok((key, body)),
        Err(error) => Err(GuildLaunchInputRefusal::Body(error)),
    }
}

/// Plain variant of the share service's refusal, without its display payload.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GuildShareRefusal {
    Forbidden,
    AccountDeletionInProgress,
    NotFound,
    Invalid,
    VersionConflict,
    StateConflict,
    Closed,
    AgentSuperseded,
    AgentAlreadyShared,
    SuccessorInLineage,
    LineageFull,
    HandoverPending,
    Disabled,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_share_status_rule(refusal, result)))]
pub fn guild_share_status(refusal: GuildShareRefusal) -> u16 {
    use GuildShareRefusal::*;
    match refusal {
        Forbidden | AccountDeletionInProgress => 403,
        NotFound => 404,
        Invalid => 400,
        VersionConflict | StateConflict | Closed | AgentSuperseded | AgentAlreadyShared
        | SuccessorInLineage | LineageFull | HandoverPending => 409,
        Disabled | Unavailable => 503,
    }
}

/// Preserve a nested share refusal or the launch service's own refusal variant.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GuildLaunchRefusal<E> {
    Share(E),
    Invalid,
    GrantNotFound,
    GrantActive,
    Disabled,
    LimitsUnconfigured,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_launch_status_rule(refusal, result)))]
pub fn guild_launch_status<E>(refusal: GuildLaunchRefusal<E>) -> Result<u16, E> {
    use GuildLaunchRefusal::*;
    match refusal {
        Share(error) => Err(error),
        Invalid => Ok(422),
        GrantNotFound => Ok(404),
        GrantActive => Ok(409),
        Disabled | LimitsUnconfigured => Ok(503),
    }
}
