verus! {

pub open spec fn erasure_row_membership_rule(
    collection: &str,
    owner_rule: bool,
    protected: bool,
    selected: Option<bool>,
    membership: RowMembership,
) -> bool {
    let author_can_erase = owner_rule
        && (collection@ == "agent_message_feedback"@ || collection@ == "agent_suggestions"@);
    let eligible = !protected || author_can_erase;
    match membership {
        RowMembership::ReadSelector => eligible && selected is None,
        RowMembership::Included => eligible && selected == Some(true),
        RowMembership::Excluded => !eligible || selected == Some(false),
    }
}

pub open spec fn erasure_abort_removal_rule<T, E>(result: &Result<T, E>, abort: bool) -> bool {
    abort == (result is Err)
}

pub open spec fn erasure_companion_commit_rule<E, T>(
    outcome: CommitResolution<E>, removed: T, confirmed: Option<T>,
) -> bool {
    confirmed == if outcome is Committed { Some(removed) } else { None }
}

pub open spec fn erasure_redaction_input_rule<T>(
    outcome: Redaction, original: T, fresh: Option<Option<T>>, next: RedactionInput<T>,
) -> bool {
    let update = outcome is Updated;
    let refused = outcome is Conflict || outcome is Waiting;
    match next {
        RedactionInput::Stop => refused || (update && fresh == Some(None)),
        RedactionInput::ReadFresh => update && fresh is None,
        RedactionInput::Use { row, already_counted } => {
            if already_counted {
                update && fresh == Some(Some(row))
            } else {
                !update && !refused && row == original
            }
        },
    }
}

pub open spec fn erasure_profile_redaction_rule(collection: &str, profile: bool) -> bool {
    profile <==> (
        collection@ == "agent_profiles"@
        || collection@ == "workspace_profiles"@
        || collection@ == "sandbox_profiles"@
        || collection@ == "agent_profile_revisions"@
        || collection@ == "workspace_profile_revisions"@
        || collection@ == "sandbox_profile_revisions"@
    )
}

pub open spec fn erasure_redaction_effect_rule(
    outcome: Redaction, counted: bool, effect: RedactionEffect,
) -> bool {
    match effect {
        RedactionEffect::CountDeleted => outcome is Deleted,
        RedactionEffect::CountRedacted => outcome is Updated && !counted,
        RedactionEffect::Retry => outcome is Conflict,
        RedactionEffect::Wait => outcome is Waiting,
        RedactionEffect::RestartDrain => outcome is DrainRequired,
        RedactionEffect::None => outcome is Unchanged || (outcome is Updated && counted),
    }
}

pub open spec fn erasure_removal_route_rule(
    collection: &str, retain_consents: bool, empty: bool, route: RemovalRoute,
) -> bool {
    &&& (route.filter is UnretainedObserver) == (collection@ == "agent_read_observers_v1"@)
    &&& (route.filter is Sandbox) == (collection@ == "sandboxes"@)
    &&& (route.filter is Usage) == (collection@ == "sandbox_usage_events"@)
    &&& (route.filter is Billing) == (collection@ == "sandbox_billing_state"@)
    &&& (route.write is Noop) == empty
    &&& (route.write is RetainConsents) == (!empty && collection@ == "users"@ && retain_consents)
    &&& (route.write is SourceLog) == (!empty && collection@ == "agent_log"@)
    &&& (route.write is Sandbox) == (!empty && collection@ == "sandboxes"@)
    &&& (route.write is GuildShare) == (!empty && collection@ == "guild_shares"@)
    &&& route.invalidate_reports == (collection@ == "sandbox_usage_report_rows"@
        || collection@ == "sandbox_usage_report_charts"@)
}

pub open spec fn erasure_removed_page_rule(
    removed: u64, expected: u64, remaining: Option<usize>, page: RemovedPage,
) -> bool {
    &&& page.count == (if removed == 0 { None } else { Some(removed) })
    &&& page.read_remaining == (removed != expected && remaining is None)
    &&& page.retry == (removed != expected && (remaining matches Some(count) && count > 0))
}

pub open spec fn erasure_remaining_row_rule<H, O>(
    hold: Option<H>, attributed: Option<Option<O>>, next: RemainingRow<H, O>,
) -> bool {
    match next {
        RemainingRow::Continue => hold is None || attributed == Some(None),
        RemainingRow::ReadOwner(reason) => hold == Some(reason) && attributed is None,
        RemainingRow::Block { owner, reason } => hold == Some(reason) && attributed == Some(Some(owner)),
    }
}

}
