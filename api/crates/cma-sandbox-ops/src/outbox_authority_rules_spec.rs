verus! {
pub open spec fn channel_grant_authority_rule(owner: bool, subject: bool, grant: bool, incarnation: bool, result: bool) -> bool {
    result <==> (owner && subject && grant && incarnation)
}
pub open spec fn channel_route_identity_rule(row_owner: bool, bot_owner: bool, connection: bool, channel: bool, binding: bool, result: bool) -> bool {
    result <==> (row_owner && bot_owner && connection && channel && binding)
}
pub open spec fn channel_requalify_rule(conflict: bool, prior: u64, observed: u64, result: bool) -> bool {
    result <==> (conflict && prior < observed)
}
pub open spec fn outbox_home_fenced_rule(status: &str, result: bool) -> bool {
    result <==> (status@ == "failed"@ || status@ == "retiring"@ || status@ == "retired"@)
}
pub open spec fn outbox_checkpoint_action_rule(matches: Option<(bool, bool)>, result: CleanupCheckpointAction) -> bool {
    match result {
        CleanupCheckpointAction::Insert => matches.is_none(),
        CleanupCheckpointAction::RetainStored => matches.is_some() && !matches.unwrap().0,
        CleanupCheckpointAction::RetainObserved => matches == Some((true, true)),
        CleanupCheckpointAction::Replace => matches == Some((true, false)),
    }
}
}
