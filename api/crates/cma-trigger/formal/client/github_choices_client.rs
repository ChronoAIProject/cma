use cma_trigger::nyxid::github::{
    choices_rules::*,
    inventory_rules::GitHubEvidenceState,
};
use vstd::prelude::*;

verus! {

pub fn check_github_choice_matches() {
    assert("other"@ != "catalog"@) by(compute);
    let foreign = github_choice_matches("catalog",Some("other"),true);
    assert(!foreign); // checks github_choice_matches_result with check_github_choice_matches in github_inventory_checks_choices_before_any_detail_read
    let bound = github_choice_matches("catalog",Some("catalog"),true);
    assert(bound);
    let denied = github_choice_matches("catalog",Some("catalog"),false);
    assert(!denied);
}

pub fn check_github_choice_admission() {
    let over = github_choice_admission(13,&[false;12]);
    assert(over is LimitExceeded); // checks github_choice_admission_result with check_github_choice_admission in github_inventory_checks_choices_before_any_detail_read
    let one = [false];
    assert(one@[0] == false);
    let invalid = github_choice_admission(1,&one);
    assert(invalid is Unavailable);
    let good = [true];
    assert(good@[0]);
    let read = github_choice_admission(1,&good);
    assert(read is Read);
}

pub fn check_github_inventory_state() {
    let unknown = github_inventory_state(None,GitHubEvidenceState::Active);
    assert(unknown is Unknown); // checks github_inventory_state_result with check_github_inventory_state in github_inventory_reads_accounts_only_for_active_choices
    let inactive = github_inventory_state(Some(false),GitHubEvidenceState::Active);
    assert(inactive is Inactive);
    let active = github_inventory_state(Some(true),GitHubEvidenceState::Active);
    assert(active is Active);
}

pub fn check_github_account_observation() {
    let bad_catalog = github_account_observation_allowed(true,false,GitHubEvidenceState::Active);
    assert(!bad_catalog); // checks github_account_observation_result with check_github_account_observation in github_inventory_reads_accounts_only_for_active_choices
    let account = github_account_observation_allowed(true,true,GitHubEvidenceState::Active);
    assert(account);
    let denied = github_account_observation_allowed(true,true,GitHubEvidenceState::Inactive);
    assert(!denied);
}

pub fn check_github_choice_source() {
    let unknown = github_choice_source(false,false);
    assert(unknown is Unknown); // checks github_choice_source_result with check_github_choice_source in github_inventory_reads_accounts_only_for_active_choices
    let organization = github_choice_source(false,true);
    assert(organization is Organization);
    let personal = github_choice_source(true,false);
    assert(personal is Personal);
}

pub fn check_github_inventory_credential(credential: &str) {
    let expired = github_inventory_credential(Some(credential), false);
    assert(expired is None); // checks github_inventory_credential_result with check_github_inventory_credential in github_inventory_requires_owner_credential_and_open_deadline_before_any_read
    let missing = github_inventory_credential(None, true);
    assert(missing is None);
    let available = github_inventory_credential(Some(credential), true);
    assert(available is Some && available->0@ == credential@);
}
}
