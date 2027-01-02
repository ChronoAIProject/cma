//! Decisions for redacting retained content and settings references.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reference_content_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentRoute {
    Gate,
    Document,
    Share,
    ShareReceipt,
    TriggerRevision,
    Settings,
    Unchanged,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures account_reference_route_rule(collection, route)))]
pub fn content_route(collection: &str) -> ContentRoute {
    if collection == "agent_log_gates" {
        ContentRoute::Gate
    } else if collection == "cma_document_artifacts" {
        ContentRoute::Document
    } else if collection == "resource_shares" {
        ContentRoute::Share
    } else if collection == "resource_share_commands" {
        ContentRoute::ShareReceipt
    } else if collection == "trigger_definition_revisions" {
        ContentRoute::TriggerRevision
    } else if collection == "platform_settings" {
        ContentRoute::Settings
    } else {
        ContentRoute::Unchanged
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures account_share_mentions_rule(accepted, audience, found)))]
pub fn share_mentions_subject(accepted: bool, audience: bool) -> bool {
    accepted || audience
}

#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures account_document_mentions_rule(recipients, shares, comments, receipts, found),
))]
pub fn document_mentions_subject(
    recipients: bool,
    shares: bool,
    comments: bool,
    receipts: bool,
) -> bool {
    recipients || shares || comments || receipts
}

#[cfg_attr(verus_keep_ghost, verus_spec(keep => ensures account_keep_reference_rule(in_cohort, keep)))]
pub fn keep_reference(in_cohort: bool) -> bool {
    !in_cohort
}

#[cfg_attr(verus_keep_ghost, verus_spec(enabled =>
    ensures account_budget_redaction_rule(was_enabled, removed, default_policy, remaining, enabled),
))]
pub fn budget_enabled_after_redaction(
    was_enabled: bool,
    removed: bool,
    default_policy: bool,
    remaining: usize,
) -> bool {
    was_enabled && (!removed || default_policy || remaining != 0)
}

#[cfg_attr(verus_keep_ghost, verus_spec(remove =>
    ensures account_settings_attribution_rule(field, actor, changed_owners, changed_spend, remove),
))]
pub fn settings_entry_removed(
    field: &str,
    actor: bool,
    changed_owners: bool,
    changed_spend: bool,
) -> bool {
    actor
        || (field == "owner_overrides" && changed_owners)
        || (field == "spend_controls" && changed_spend)
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures account_observed_content_route_rule(route, matched, selected),
))]
pub fn observed_content_route(route: ContentRoute, matched: bool) -> ContentRoute {
    if matches!(route, ContentRoute::Gate) || matched {
        route
    } else {
        ContentRoute::Unchanged
    }
}
