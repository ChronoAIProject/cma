use cma_service_migrations::{
    check_active_checksum, completion_state, confirm_ledger_write, effect_was_dispatched,
    finish_lock_observation, followup_claim, fresh_claim, ledger_acknowledgement_steps,
    ledger_dispatch, ledger_lease_selector, ledger_receipt, migration_namespace_exists,
    plan_ledger_finish, plan_ledger_preflight, require_activation_receipt, require_completion_link,
    AcknowledgeLedger, ActiveLease, CompletionState, LedgerWrite, LockFields,
};
use vstd::prelude::*;

verus! {

pub fn preflight_selects_the_first_invalid_lock_observation() {
    proof { reveal_strlit(""); reveal_strlit("holder"); }
    let clock = 7u8;
    let command = 8u8;
    let missing_fence = plan_ledger_preflight(LockFields {
        fence: None, expires_at: Some(&clock), holder: Some(""), pending: Some(true),
        strict: Some(true), pending_checksum: None, pending_label: None, pending_command: Some(&command), active: Some("cut"),
    });
    let missing_evidence = plan_ledger_preflight(LockFields {
        fence: Some(0), expires_at: Some(&clock), holder: Some(""), pending: Some(true),
        strict: Some(true), pending_checksum: None, pending_label: None, pending_command: Some(&command), active: Some("cut"),
    });
    let strict = plan_ledger_preflight(LockFields {
        fence: Some(3), expires_at: Some(&clock), holder: Some("holder"), pending: Some(false),
        strict: Some(true), pending_checksum: None, pending_label: None, pending_command: None::<&u8>, active: Some("cut"),
    });
    assert((missing_fence matches Err(reason) && reason@ == "invalid migration lock"@) && (missing_evidence matches Err(reason) && reason@ == "invalid pending effect"@) && (strict matches Ok(plan) && plan.check_activation && plan.active == Some("cut"))); // checks preflight_lock_rule as ledger-preflight with ledger::preflight_selects_the_first_invalid_lock_observation in ledger_rules::tests::preflight_custody
}

pub fn activation_and_active_identity_require_exact_evidence() {
    let found = require_activation_receipt(Some(&5u8));
    let absent = require_activation_receipt::<u8>(None);
    assert(found is Ok && (absent matches Err(reason) && reason@ == "migration activation receipt missing"@)); // checks activation_receipt_rule as ledger-activation with ledger::activation_and_active_identity_require_exact_evidence in ledger_rules::tests::preflight_custody
    let active = check_active_checksum(Some("exact"), "exact");
    let missing = check_active_checksum(None, "exact");
    let foreign = check_active_checksum(Some("different"), "exact");
    assert(active is Ok && missing is Err && (foreign matches Err(reason) && reason@ == "active migration checksum mismatch"@)); // checks active_checksum_rule as ledger-checksum with ledger::activation_and_active_identity_require_exact_evidence in ledger_rules::tests::preflight_custody
    let namespace_exists = migration_namespace_exists(Some(48));
    let missing = migration_namespace_exists(Some(26));
    let foreign_error = migration_namespace_exists(None);
    assert(namespace_exists && !missing && !foreign_error); // checks namespace_exists_rule as ledger-namespace with ledger::activation_and_active_identity_require_exact_evidence in ledger_rules::tests::preflight_custody
}

pub fn completion_and_dispatch_require_ledger_custody() {
    let stored = completion_state(Some(21u8));
    let unknown = completion_state::<u8>(None);
    assert((stored matches CompletionState::Inspect(value) && value == 21u8) && unknown is NotCompleted); // checks completion_state_rule as ledger-completion-state with ledger::completion_and_dispatch_require_ledger_custody in ledger_rules::tests::completion_custody
    let link = require_completion_link(Some(32u8));
    let drift = require_completion_link::<u8>(None);
    assert((link matches Ok(value) && value == 32u8) && (drift matches Err(reason) && reason@ == "migration completion drift"@)); // checks linked_completion_rule as ledger-completion-link with ledger::completion_and_dispatch_require_ledger_custody in ledger_rules::tests::completion_custody
    let observed = finish_lock_observation(Some(19u8));
    let lease_lost = finish_lock_observation::<u8>(None);
    assert((observed matches Ok(value) && value == 19u8) && (lease_lost matches Err(reason) && reason@ == "migration lease lost"@)); // checks finish_lock_observation_rule as ledger-finish-lock with ledger::completion_and_dispatch_require_ledger_custody in ledger_rules::tests::completion_custody
    let pending = effect_was_dispatched(Some(true));
    let idle = effect_was_dispatched(Some(false));
    let missing = effect_was_dispatched(None);
    assert(pending && !idle && !missing); // checks effect_dispatched_rule as ledger-dispatched with ledger::completion_and_dispatch_require_ledger_custody in ledger_rules::tests::completion_custody
}

pub fn write_readback_has_distinct_fence_errors() {
    let lease = confirm_ledger_write(LedgerWrite::Renew, 0);
    let dispatch = confirm_ledger_write(LedgerWrite::Dispatch, 2);
    let acknowledge = confirm_ledger_write(LedgerWrite::Acknowledge, 0);
    let attempt = confirm_ledger_write(LedgerWrite::FinishAttempt, 0);
    let exact = confirm_ledger_write(LedgerWrite::Acknowledge, 1);
    assert((lease matches Err(reason) && reason@ == "migration lease lost"@) && (dispatch matches Err(reason) && reason@ == "migration dispatch fence lost"@) && (acknowledge matches Err(reason) && reason@ == "migration effect acknowledgement fence lost"@) && (attempt matches Err(reason) && reason@ == "migration attempt changed"@) && exact is Ok); // checks ledger_write_rule as ledger-write with ledger::write_readback_has_distinct_fence_errors in ledger_rules::tests::write_custody
    let success = plan_ledger_finish(true, false);
    let replay = plan_ledger_finish(true, true);
    let failed = plan_ledger_finish(false, false);
    assert(success.outcome@ == "completed"@ && success.clear_holder && success.require_idle && success.insert_completion && !replay.insert_completion && replay.clear_holder && failed.outcome@ == "failed"@ && !failed.insert_completion && !failed.clear_holder && !failed.require_idle); // checks ledger_finish_rule as ledger-finish with ledger::write_readback_has_distinct_fence_errors in ledger_rules::tests::write_custody
}

pub fn writes_preserve_the_selected_identity_and_order() {
    let selector = ledger_lease_selector("service", ActiveLease {
        migration: "phase", checksum: "checksum", holder: "attempt:current", fence: 11,
    });
    assert(selector.service == "service" && selector.migration == "phase" && selector.checksum == "checksum" && selector.holder == "attempt:current" && selector.fence == 11); // checks ledger_lease_selector_rule as ledger-lease-selector with ledger::writes_preserve_the_selected_identity_and_order in ledger_rules::tests::write_custody
    let body = 23u8;
    let dispatch = ledger_dispatch("digest", "prepare", &body);
    assert(dispatch.digest == "digest" && dispatch.label == "prepare" && dispatch.command == &body); // checks ledger_dispatch_rule as ledger-dispatch-plan with ledger::writes_preserve_the_selected_identity_and_order in ledger_rules::tests::write_custody
    let steps = ledger_acknowledgement_steps("attempt:current", 11, "digest", "applied");
    assert(steps@ == seq![ AcknowledgeLedger::Clear { pending_checksum: "digest" }, AcknowledgeLedger::Record { attempt: "attempt:current", fence: 11, digest: "digest", outcome: "applied" }, ]); // checks ledger_ack_steps_rule as ledger-ack-sequence with ledger::writes_preserve_the_selected_identity_and_order in ledger_rules::tests::write_custody
    let receipt = ledger_receipt("service", ActiveLease {
        migration: "phase", checksum: "checksum", holder: "attempt:current", fence: 11,
    });
    assert(receipt.service == "service" && receipt.migration == "phase" && receipt.checksum == "checksum" && receipt.attempt == "attempt:current" && receipt.fence == 11); // checks ledger_receipt_rule as ledger-receipt with ledger::writes_preserve_the_selected_identity_and_order in ledger_rules::tests::write_custody
}

pub fn claims_distinguish_fresh_legacy_and_followup_authority() {
    let legacy = fresh_claim(true, "attempt:legacy");
    let current = fresh_claim(false, "attempt:strict");
    assert(legacy.legacy && !legacy.followup && legacy.attempt == "attempt:legacy" && !current.legacy && !current.followup && current.attempt == "attempt:strict"); // checks legacy_claim_rule as ledger-claim-fresh with ledger::claims_distinguish_fresh_legacy_and_followup_authority in ledger_rules::tests::claim_custody
    let followup = followup_claim("attempt:followup");
    assert(!followup.legacy && followup.followup && followup.attempt == "attempt:followup"); // checks followup_claim_rule as ledger-claim-followup with ledger::claims_distinguish_fresh_legacy_and_followup_authority in ledger_rules::tests::claim_custody
}

}
