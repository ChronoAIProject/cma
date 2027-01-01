use cma_sandbox_ops::outbox_row_state_rules::*;
use cma_sandbox_ops::outbox_retire_plan_rules::{RetirementMintTarget, RetirementPlanLink};
use cma_types::CompensationDebtKind;
use vstd::prelude::*;

verus! {

pub fn check_outbox_row_class_rule() {
    let unexpected = outbox_row_class(CompensationDebtKind::PoolClaimCleanup, true);
    assert(unexpected is PoolClaimCleanup); // checks outbox_row_class_rule with outbox_row_state_client::check_outbox_row_class_rule in outbox_row_state::original_outbox_decoder_routes
    let mint = outbox_row_class(CompensationDebtKind::CredentialRevoke, true);
    assert(mint is MintGuard);
}

pub fn check_native_debt_payload_route_rule() {
    let mixed = native_debt_payload_route(CompensationDebtKind::HomeStorageRelease, 2, false, true, true);
    assert(mixed is HomeGroup); // checks native_debt_payload_route_rule with outbox_row_state_client::check_native_debt_payload_route_rule in outbox_row_state::original_outbox_decoder_routes
    let single = native_debt_payload_route(CompensationDebtKind::HomeStorageRelease, 1, false, true, false);
    assert(single is HomeReservation);
}

pub fn check_historical_debt_payload_route_rule() {
    let unsupported = historical_debt_payload_route(CompensationDebtKind::ChannelUnbind);
    assert(unsupported is InvalidChannel); // checks historical_debt_payload_route_rule with outbox_row_state_client::check_historical_debt_payload_route_rule in outbox_row_state::original_outbox_decoder_routes
    let home = historical_debt_payload_route(CompensationDebtKind::HomeStorageRelease);
    assert(home is Home);
}

pub fn check_debt_targets_envelope_rule() {
    let extra = debt_targets_envelope(2, true);
    assert(!extra); // checks debt_targets_envelope_rule with outbox_row_state_client::check_debt_targets_envelope_rule in outbox_row_state::original_outbox_decoder_routes
    let exact = debt_targets_envelope(1, true);
    assert(exact);
}

pub fn check_historical_mint_present_rule() {
    let partial = historical_mint_present(false, false, true);
    assert(partial); // checks historical_mint_present_rule with outbox_row_state_client::check_historical_mint_present_rule in outbox_row_state::original_outbox_decoder_routes
    let no_mint = historical_mint_present(false, false, false);
    assert(!no_mint);
}

pub fn check_debt_resource_kind_rule() {
    let no_home = debt_resource_kind(CompensationDebtKind::HomeStorageRelease, false);
    assert(!no_home); // checks debt_resource_kind_rule with outbox_row_state_client::check_debt_resource_kind_rule in outbox_row_state::original_outbox_decoder_routes
    let channel = debt_resource_kind(CompensationDebtKind::ChannelUnbind, false);
    assert(channel);
}

pub fn check_debt_target_collision_rule() {
    let clash = debt_target_collision(Some(false));
    assert(clash is Conflict); // checks debt_target_collision_rule with outbox_row_state_client::check_debt_target_collision_rule in outbox_row_state::outbox_targets_keep_sorted_identity_and_first_refusal
    let duplicate = debt_target_collision(Some(true));
    assert(duplicate is Duplicate);
}

pub fn check_historical_issuance_flag_rule() {
    let malformed = historical_issuance_flag(Err(()));
    assert(malformed is Err); // checks historical_issuance_flag_rule with outbox_row_state_client::check_historical_issuance_flag_rule in outbox_row_state::original_outbox_decoder_routes
    let absent = historical_issuance_flag(Ok(None));
    assert(absent == Ok(false));
}

pub fn check_historical_key_array_rule() {
    let scalar = historical_key_array(Some(false));
    assert(scalar is Invalid); // checks historical_key_array_rule with outbox_row_state_client::check_historical_key_array_rule in outbox_row_state::original_outbox_decoder_routes
    let absent = historical_key_array(None);
    assert(absent is Empty);
}

pub fn check_positive_channel_binding_version_rule() {
    let zero = positive_channel_binding_version(0);
    assert(!zero); // checks positive_channel_binding_version_rule with outbox_row_state_client::check_positive_channel_binding_version_rule in outbox_row_state::outbox_targets_keep_sorted_identity_and_first_refusal
    let first = positive_channel_binding_version(1);
    assert(first);
}

pub fn check_stored_source_key_matches_rule() {
    let foreign = stored_source_key_matches(Some("other"), "source");
    assert(!foreign); // checks stored_source_key_matches_rule with outbox_row_state_client::check_stored_source_key_matches_rule in outbox_row_state::outbox_targets_keep_sorted_identity_and_first_refusal
    let exact = stored_source_key_matches(Some("source"), "source");
    assert(exact);
}

pub fn check_row_link_identity_rule() {
    let link = RetirementPlanLink { operation: "retire", fence: 11 };
    let foreign = row_link_identity(Some("other"), Some(link), "key", link);
    assert(!foreign); // checks row_link_identity_rule with outbox_row_state_client::check_row_link_identity_rule in outbox_row_state::outbox_targets_keep_sorted_identity_and_first_refusal
    let exact = row_link_identity(Some("key"), Some(link), "key", link);
    assert(exact);
}

pub fn check_row_link_admission_rule() {
    let no_mint = row_link_admission(true, false);
    assert(!no_mint); // checks row_link_admission_rule with outbox_row_state_client::check_row_link_admission_rule in outbox_row_state::outbox_targets_keep_sorted_identity_and_first_refusal
    let exact = row_link_admission(true, true);
    assert(exact);
}

pub fn check_row_mint_included_rule() {
    let mint = RetirementMintTarget { operation: "issued", provider: "issuer", digest: "original" };
    let changed = RetirementMintTarget { operation: "issued", provider: "issuer", digest: "different" };
    let targets = [Some(changed)];
    let foreign = row_mint_included(mint, &targets);
    assert(!foreign); // checks row_mint_included_rule with outbox_row_state_client::check_row_mint_included_rule in outbox_row_state::outbox_targets_keep_sorted_identity_and_first_refusal
    let originals = [None, Some(mint)];
    let exact = row_mint_included(mint, &originals);
    assert(exact);
}

pub fn check_debt_has_payable_targets_rule() {
    let empty = debt_has_payable_targets(0);
    assert(!empty); // checks debt_has_payable_targets_rule with outbox_row_state_client::check_debt_has_payable_targets_rule in outbox_row_state::outbox_targets_keep_sorted_identity_and_first_refusal
    let first = debt_has_payable_targets(1);
    assert(first);
}

}
