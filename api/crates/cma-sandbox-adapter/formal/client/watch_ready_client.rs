use cma_sandbox_adapter::watch_ready_policy::*;
use vstd::prelude::*;

verus! {

pub fn empty_name_refuses_before_watching() {
    proof { reveal_strlit(""); reveal_strlit("member"); }
    let empty = readiness_watch_name_nonempty("");
    let name = readiness_watch_name_nonempty("member");
    assert(name && !empty); // checks readiness_watch_name_nonempty_rule with watch_ready::empty_name_refuses_before_watching in watch_ready::named_watch_rules_keep_the_original_observations
}

pub fn selector_syntax_and_controls_cannot_enter_the_name() {
    let plain = readiness_watch_selector_char(97);
    let comma = readiness_watch_selector_char(44);
    let equals = readiness_watch_selector_char(61);
    let backslash = readiness_watch_selector_char(92);
    let slash = readiness_watch_selector_char(47);
    let control = readiness_watch_selector_char(159);
    assert(plain && !comma && !equals && !backslash && !slash && !control); // checks readiness_watch_selector_char_rule with watch_ready::selector_syntax_and_controls_cannot_enter_the_name in watch_ready::named_watch_rules_keep_the_original_observations
}

pub fn selector_checks_every_scalar() {
    proof {
        reveal_strlit("");
        reveal_strlit("ab");
        reveal_strlit("/ab");
        reveal_strlit("ab/");
        assert("ab"@.len() == 2);
        assert("/ab"@[0] == '/');
        assert("ab/"@[2] == '/');
        assert forall |i: int| 0 <= i < "ab"@.len() implies
            readiness_watch_selector_char_rule((#[trigger] "ab"@[i]) as u32, true) by {
            assert(i == 0 || i == 1);
        }
    }
    let empty = readiness_watch_selector_allowed("");
    let plain = readiness_watch_selector_allowed("ab");
    let first = readiness_watch_selector_allowed("/ab");
    let last = readiness_watch_selector_allowed("ab/");
    assert(!empty && plain && !first && !last); // checks readiness_watch_selector_rule with watch_ready::selector_checks_every_scalar in watch_ready::named_watch_rules_keep_the_original_observations
}

pub fn watch_preserves_only_nonempty_resource_versions() {
    proof { reveal_strlit(""); reveal_strlit("observed"); }
    let original = readiness_watch_resource_version(Some("observed"));
    let empty = readiness_watch_resource_version(Some(""));
    let missing = readiness_watch_resource_version(None);
    assert(original == Some("observed") && empty is None && missing is None); // checks readiness_watch_resource_version_rule with watch_ready::watch_preserves_only_nonempty_resource_versions in watch_ready::named_watch_rules_keep_the_original_observations
}

pub fn only_gone_expires_the_watch_checkpoint() {
    let gone = readiness_watch_version_expired(410);
    let forbidden = readiness_watch_version_expired(403);
    let retry = readiness_watch_version_expired(503);
    assert(gone && !forbidden && !retry); // checks readiness_watch_version_expired_rule with watch_ready::only_gone_expires_the_watch_checkpoint in watch_ready::named_watch_rules_keep_the_original_observations
}

pub fn only_the_watched_name_matches() {
    proof { reveal_strlit("member"); reveal_strlit("other"); }
    let exact = readiness_watch_exact_name("member", "member");
    let foreign = readiness_watch_exact_name("other", "member");
    assert(exact && !foreign); // checks readiness_watch_exact_name_rule with watch_ready::only_the_watched_name_matches in watch_ready::named_watch_rules_keep_the_original_observations
}

pub fn only_a_positive_startup_bookmark_completes_sync() {
    proof { reveal_strlit("true"); reveal_strlit("false"); }
    let yes = readiness_watch_initial_bookmark(Some("true"));
    let no = readiness_watch_initial_bookmark(Some("false"));
    let absent = readiness_watch_initial_bookmark(None);
    assert(yes && !no && !absent); // checks readiness_watch_initial_bookmark_rule with watch_ready::only_a_positive_startup_bookmark_completes_sync in watch_ready::named_watch_rules_keep_the_original_observations
}

pub fn only_fresh_or_expired_initial_streams_clear_the_version() {
    let expired = readiness_watch_clear_checkpoint(true, false);
    let initial = readiness_watch_clear_checkpoint(false, true);
    let settled = readiness_watch_clear_checkpoint(false, false);
    assert(expired && initial && !settled); // checks readiness_watch_clear_checkpoint_rule with watch_ready::only_fresh_or_expired_initial_streams_clear_the_version in watch_ready::named_watch_rules_keep_the_original_observations
}

pub fn a_deletion_changes_an_existing_or_unsynced_slot() {
    let removed = readiness_watch_deleted_changed(true, true);
    let initial = readiness_watch_deleted_changed(false, false);
    let already_absent = readiness_watch_deleted_changed(false, true);
    assert(removed && initial && !already_absent); // checks readiness_watch_deleted_changed_rule with watch_ready::a_deletion_changes_an_existing_or_unsynced_slot in watch_ready::named_watch_rules_keep_the_original_observations
}

pub fn only_a_new_uid_or_generation_refreshes_the_first_observation() {
    proof { reveal_strlit("old"); reveal_strlit("new"); }
    let first = readiness_watch_new_incarnation(None, Some("old"), Some(1));
    let same = readiness_watch_new_incarnation(Some((Some("old"), Some(1))), Some("old"), Some(1));
    let changed_uid = readiness_watch_new_incarnation(Some((Some("old"), Some(1))), Some("new"), Some(1));
    let changed_generation = readiness_watch_new_incarnation(Some((Some("old"), Some(1))), Some("old"), Some(2));
    assert(first && !same && changed_uid && changed_generation); // checks readiness_watch_new_incarnation_rule with watch_ready::only_a_new_uid_or_generation_refreshes_the_first_observation in watch_ready::named_watch_rules_keep_the_original_observations
}

pub fn provider_timeout_stays_between_one_and_290_seconds() {
    let empty = readiness_watch_timeout_secs(0);
    let middle = readiness_watch_timeout_secs(8);
    let maximum = readiness_watch_timeout_secs(u64::MAX);
    assert(empty == 1 && middle == 8 && maximum == 290); // checks readiness_watch_timeout_secs_rule with watch_ready::provider_timeout_stays_between_one_and_290_seconds in watch_ready::named_watch_rules_keep_the_original_observations
}

pub fn only_a_waiting_watch_completes_on_the_initial_end() {
    let initial = readiness_watch_bookmark(true, false, true);
    let already_seen = readiness_watch_bookmark(true, true, true);
    let ordinary = readiness_watch_bookmark(true, false, false);
    let complete = readiness_watch_bookmark(false, false, true);
    assert(initial == (false, true, true) && already_seen == (false, true, false) && ordinary == (true, false, false) && complete == (false, false, false)); // checks readiness_watch_bookmark_rule with watch_ready::only_a_waiting_watch_completes_on_the_initial_end in watch_ready::tests::named_watch_routes_startup_bookmarks_and_provider_errors
}

pub fn only_transient_watch_errors_retry() {
    let delayed = readiness_watch_error(7u8, true);
    let permanent = readiness_watch_error(11u8, false);
    assert(delayed.is_ok() && permanent == Err(11u8)); // checks readiness_watch_error_rule with watch_ready::only_transient_watch_errors_retry in watch_ready::tests::named_watch_routes_startup_bookmarks_and_provider_errors
}

}
