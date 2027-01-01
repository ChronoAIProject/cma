//! Account record membership and the count released by a committed delete.

use cma_kit_mongo::transactions::CommitResolution;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("batch_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RowMembership {
    ReadSelector,
    Included,
    Excluded,
}

#[cfg_attr(verus_keep_ghost, verus_spec(membership =>
    ensures erasure_row_membership_rule(collection, owner_rule, protected, selected, membership),
))]
pub fn row_membership(
    collection: &str,
    owner_rule: bool,
    protected: bool,
    selected: Option<bool>,
) -> RowMembership {
    let author_can_erase =
        owner_rule && (collection == "agent_message_feedback" || collection == "agent_suggestions");
    if protected && !author_can_erase {
        return RowMembership::Excluded;
    }
    match selected {
        None => RowMembership::ReadSelector,
        Some(true) => RowMembership::Included,
        Some(false) => RowMembership::Excluded,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(abort =>
    ensures erasure_abort_removal_rule(result, abort),
))]
pub fn abort_removal<T, E>(result: &Result<T, E>) -> bool {
    result.is_err()
}

#[cfg_attr(verus_keep_ghost, verus_spec(confirmed =>
    ensures erasure_companion_commit_rule(outcome, removed, confirmed),
))]
pub fn confirmed_removal<E, T>(outcome: CommitResolution<E>, removed: T) -> Option<T> {
    match outcome {
        CommitResolution::Committed => Some(removed),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redaction {
    Unchanged,
    Deleted,
    Updated,
    Conflict,
    Waiting,
    DrainRequired,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RedactionInput<T> {
    Stop,
    ReadFresh,
    Use { row: T, already_counted: bool },
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures erasure_redaction_input_rule(outcome, original, fresh, next),
))]
pub fn redaction_input<T>(
    outcome: Redaction,
    original: T,
    fresh: Option<Option<T>>,
) -> RedactionInput<T> {
    match outcome {
        Redaction::Conflict | Redaction::Waiting => RedactionInput::Stop,
        Redaction::Updated => match fresh {
            None => RedactionInput::ReadFresh,
            Some(Some(row)) => RedactionInput::Use {
                row,
                already_counted: true,
            },
            Some(None) => RedactionInput::Stop,
        },
        _ => RedactionInput::Use {
            row: original,
            already_counted: false,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(profile =>
    ensures erasure_profile_redaction_rule(collection, profile),
))]
pub fn redact_as_profile(collection: &str) -> bool {
    collection == "agent_profiles"
        || collection == "workspace_profiles"
        || collection == "sandbox_profiles"
        || collection == "agent_profile_revisions"
        || collection == "workspace_profile_revisions"
        || collection == "sandbox_profile_revisions"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RedactionEffect {
    None,
    CountDeleted,
    CountRedacted,
    Retry,
    Wait,
    RestartDrain,
}

#[cfg_attr(verus_keep_ghost, verus_spec(effect =>
    ensures erasure_redaction_effect_rule(outcome, counted, effect),
))]
pub fn redaction_effect(outcome: Redaction, counted: bool) -> RedactionEffect {
    match outcome {
        Redaction::Updated if !counted => RedactionEffect::CountRedacted,
        Redaction::Deleted => RedactionEffect::CountDeleted,
        Redaction::Conflict => RedactionEffect::Retry,
        Redaction::Waiting => RedactionEffect::Wait,
        Redaction::DrainRequired => RedactionEffect::RestartDrain,
        _ => RedactionEffect::None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RemovalFilter {
    UnretainedObserver,
    Sandbox,
    Usage,
    Billing,
    Identifiers,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RemovalWrite {
    Noop,
    RetainConsents,
    SourceLog,
    Sandbox,
    GuildShare,
    Many,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RemovalRoute {
    pub filter: RemovalFilter,
    pub write: RemovalWrite,
    pub invalidate_reports: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures erasure_removal_route_rule(collection, retain_consents, empty, route),
))]
pub fn removal_route(collection: &str, retain_consents: bool, empty: bool) -> RemovalRoute {
    let filter = if collection == "agent_read_observers_v1" {
        RemovalFilter::UnretainedObserver
    } else if collection == "sandboxes" {
        RemovalFilter::Sandbox
    } else if collection == "sandbox_usage_events" {
        RemovalFilter::Usage
    } else if collection == "sandbox_billing_state" {
        RemovalFilter::Billing
    } else {
        RemovalFilter::Identifiers
    };
    let write = if empty {
        RemovalWrite::Noop
    } else if collection == "users" && retain_consents {
        RemovalWrite::RetainConsents
    } else if collection == "agent_log" {
        RemovalWrite::SourceLog
    } else if collection == "sandboxes" {
        RemovalWrite::Sandbox
    } else if collection == "guild_shares" {
        RemovalWrite::GuildShare
    } else {
        RemovalWrite::Many
    };
    RemovalRoute {
        filter,
        write,
        invalidate_reports: collection == "sandbox_usage_report_rows"
            || collection == "sandbox_usage_report_charts",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RemovedPage {
    pub count: Option<u64>,
    pub read_remaining: bool,
    pub retry: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(page =>
    ensures erasure_removed_page_rule(removed, expected, remaining, page),
))]
pub fn removed_page(removed: u64, expected: u64, remaining: Option<usize>) -> RemovedPage {
    RemovedPage {
        count: if removed == 0 { None } else { Some(removed) },
        read_remaining: removed != expected && remaining.is_none(),
        retry: removed != expected && matches!(remaining, Some(count) if count > 0),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RemainingRow<H, O> {
    Continue,
    ReadOwner(H),
    Block { owner: O, reason: H },
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures erasure_remaining_row_rule(hold, attributed, next),
))]
pub fn remaining_row<H, O>(hold: Option<H>, attributed: Option<Option<O>>) -> RemainingRow<H, O> {
    match (hold, attributed) {
        (Some(reason), None) => RemainingRow::ReadOwner(reason),
        (Some(reason), Some(Some(owner))) => RemainingRow::Block { owner, reason },
        _ => RemainingRow::Continue,
    }
}
