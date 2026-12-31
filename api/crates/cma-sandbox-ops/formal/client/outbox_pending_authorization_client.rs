use cma_sandbox_ops::{outbox_payable_mint_rules::ReferenceResource, outbox_pending_authorization_rules::*};
use vstd::prelude::*;

verus! {

pub fn check_pending_status_read_rule() {
    let workspace_channel = pending_status_read(ReferenceResource::Workspace("workspace"), PendingDebtIntent::Channel);
    assert(!workspace_channel); // checks pending_status_read_rule with outbox_pending_authorization_client::check_pending_status_read_rule in outbox_pending_authorization::pending_authorization_preserves_lease_and_evidence_order
    let sandbox_group = pending_status_read(ReferenceResource::Sandbox("sandbox"), PendingDebtIntent::HomeGroup);
    assert(sandbox_group);
}

pub fn check_pending_lease_rule() {
    let rollback = pending_lease(ReferenceResource::Sandbox("sandbox"), PendingDebtIntent::Credential, Some("paused"));
    assert(rollback matches Some(plan) && plan.phase@ == "fencing_rollback"@ && plan.extra is ReviveRollback); // checks pending_lease_rule with outbox_pending_authorization_client::check_pending_lease_rule in outbox_pending_authorization::pending_authorization_preserves_lease_and_evidence_order
    let invalid = pending_lease(ReferenceResource::Workspace("workspace"), PendingDebtIntent::Credential, None);
    assert(invalid is None);
}

pub fn check_pending_sole_dispatch_rule(first: &u8, second: &u8) {
    let duplicate = pending_sole_dispatch(&[Some(first), Some(second)]);
    assert(duplicate is None); // checks pending_sole_dispatch_rule with outbox_pending_authorization_client::check_pending_sole_dispatch_rule in outbox_pending_authorization::pending_authorization_preserves_lease_and_evidence_order
    let only = pending_sole_dispatch(&[Some(first)]);
    assert(only == Some(first));
}

pub fn check_pending_revive_cause_rule() {
    let missing = pending_revive_cause(None);
    assert(!missing); // checks pending_revive_cause_rule with outbox_pending_authorization_client::check_pending_revive_cause_rule in outbox_pending_authorization::pending_authorization_preserves_lease_and_evidence_order
    let accepted = pending_revive_cause(Some("effect_refused"));
    assert(accepted);
}

pub fn check_pending_revive_digest_rule() {
    let missing = pending_revive_digest(None);
    assert(!missing); // checks pending_revive_digest_rule with outbox_pending_authorization_client::check_pending_revive_digest_rule in outbox_pending_authorization::pending_authorization_preserves_lease_and_evidence_order
}

pub fn check_pending_failed_home_rule() {
    let origin = PendingHomeOrigin { sandbox: "sandbox", operation: "create", fence: 7 };
    let release = PendingHomeRelease { operation: Some("create"), fence: Some(7) };
    let expected = PendingDispatchMarker {
        field_count: 6, operation: "create", fence: 7, allocation: "allocation",
        generation: 3, digest: "digest", single_post: true,
    };
    let missing = pending_failed_home("sandbox", origin, release, Some(expected), [Some(expected), None]);
    assert(!missing); // checks pending_failed_home_rule with outbox_pending_authorization_client::check_pending_failed_home_rule in outbox_pending_authorization::pending_marker_matches_original_bson_equality
    let complete = pending_failed_home("sandbox", origin, release, Some(expected), [Some(expected), Some(expected)]);
    assert(complete);
}

}
