#![feature(proc_macro_hygiene)]

mod shared_budget;

use cma_platform::platform_service::SandboxQuotaOverride;
use cma_platform::platform::ConcurrencySettings;
use cma_platform::profile_authoring::skills::{
    release_key as catalogue_release_key, valid_skill_id,
};
use cma_platform::rules::*;
use cma_platform::profiles::index_plan::profile_index_targets;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_activity_duplicate_batch(write_concern_error: bool, codes: &[i32]) {
    let unconfirmed = confirmed_activity_duplicate_batch(true, &[11000]);
    assert(!unconfirmed); // checks activity_duplicate_batch_rule with check_activity_duplicate_batch in operator::activity_batch_retry_requires_confirmed_duplicate_only_reply
    let repeated = confirmed_activity_duplicate_batch(false, &[11000, 11000]);
    assert(repeated);
    let malformed = confirmed_activity_duplicate_batch(false, &[11000, 121]);
    assert(!malformed);
    let absent = confirmed_activity_duplicate_batch(false, &[]);
    assert(!absent);
    let confirmed = confirmed_activity_duplicate_batch(write_concern_error, codes);
    assert(confirmed ==> !write_concern_error && codes@.len() > 0);
    assert(confirmed ==> forall|i: int| 0 <= i < codes@.len() ==> #[trigger] codes@[i] == 11000);
}

pub fn check_activity_query_index(
    exclude_successful_reads: bool, actor_filtered: bool, action_filtered: bool,
    audit_ready: bool, global_ready: bool,
) {
    let both = activity_query_index(true, false, false, true, true);
    assert(both is Audit); // checks activity_index_rule with check_activity_query_index in operator::activity_index_selection_keeps_fallback_and_scoped_queries
    let global = activity_query_index(true, false, false, false, true);
    assert(global is Global);
    let scoped = activity_query_index(true, false, true, true, true);
    assert(scoped is Unhinted);
    let unavailable = activity_query_index(true, false, false, false, false);
    assert(unavailable is Unhinted);
    let index = activity_query_index(
        exclude_successful_reads, actor_filtered, action_filtered, audit_ready, global_ready,
    );
    let default_audit = exclude_successful_reads && !actor_filtered && !action_filtered;
    assert((index is Audit) <==> (default_audit && audit_ready));
    assert((index is Global) <==> (default_audit && !audit_ready && global_ready));
    assert((index is Unhinted) <==> (!default_audit || (!audit_ready && !global_ready)));
}

pub fn check_profile_command_kind(bytes: &[u8]) {
    let plain_bytes: &[u8] = &[b'x'; 1];
    assert(plain_bytes@ =~= seq![b'x']);
    let plain = classify_profile_command(plain_bytes);
    assert(plain == Some(ProfileCommandKind::SingleLine)); // checks profile_command_kind_rule with check_profile_command_kind in profile_commands_preserve_byte_and_heredoc_boundaries
    let multiline_bytes: &[u8] = &[b'\n'; 1];
    assert(multiline_bytes@ =~= seq![b'\n']);
    assert(multiline_bytes@[0] == b'\n');
    assert(forall|i: int| 0 <= i < multiline_bytes@.len() ==> #[trigger] multiline_bytes@[i] != 0);
    assert(exists|i: int| 0 <= i < multiline_bytes@.len() && #[trigger] multiline_bytes@[i] == b'\n');
    let multiline = classify_profile_command(multiline_bytes);
    assert(multiline == Some(ProfileCommandKind::Multiline));
    let nul_bytes: &[u8] = &[0u8; 1];
    assert(nul_bytes@ =~= seq![0u8]);
    assert(nul_bytes@[0] == 0);
    let with_nul = classify_profile_command(nul_bytes);
    assert(with_nul is None);
    let result = classify_profile_command(bytes);
    assert(result is Some ==> 0 < bytes@.len() <= 4096);
    assert(result is Some ==> forall|i: int| 0 <= i < bytes@.len() ==> #[trigger] bytes@[i] != 0);
    assert(result == Some(ProfileCommandKind::Multiline) ==>
        exists|i: int| 0 <= i < bytes@.len() && #[trigger] bytes@[i] == b'\n');
}

pub fn check_profile_command_admission(kind: Option<ProfileCommandKind>, complete: bool) {
    let unclosed = require_profile_command(Some(ProfileCommandKind::Multiline), false, 8u8);
    assert(unclosed == Err(8)); // checks profile_command_admission_rule with check_profile_command_admission in profile_commands_preserve_byte_and_heredoc_boundaries
    let closed = require_profile_command(Some(ProfileCommandKind::Multiline), true, 8u8);
    assert(closed == Ok(()));
    let single = require_profile_command(Some(ProfileCommandKind::SingleLine), false, 8u8);
    assert(single == Ok(()));
    let invalid = require_profile_command(None, true, 8u8);
    assert(invalid == Err(8));
    let result = require_profile_command(kind, complete, 8u8);
    assert(kind is None ==> result == Err(8));
    assert(kind == Some(ProfileCommandKind::Multiline) ==> (result == Ok(())) == complete);
}

pub fn check_internal_profile_visibility(internal: bool, private: bool) {
    let refused = require_internal_profile_privacy(true, false, 9u8);
    assert(refused == Err(9)); // checks internal_profile_visibility_rule with check_internal_profile_visibility in internal_profiles_require_private_visibility
    let service = require_internal_profile_privacy(true, true, 9u8);
    assert(service == Ok(()));
    let public = require_internal_profile_privacy(false, false, 9u8);
    assert(public == Ok(()));
    let result = require_internal_profile_privacy(internal, private, 9u8);
    assert((result == Err(9)) <==> internal && !private);
}

pub fn check_heredoc_marker(line: &[u8]) {
    let markers: &[u8] = &[b'<'; 3];
    assert(markers@ =~= seq![b'<', b'<', b'<']);
    assert(markers@[0] == b'<' && markers@[1] == b'<' && markers@[2] == b'<');
    let first = first_heredoc_marker(markers);
    assert(first == Some(0)); // checks heredoc_marker_rule with check_heredoc_marker in profile_commands_preserve_byte_and_heredoc_boundaries
    let empty: &[u8] = &[];
    let missing = first_heredoc_marker(empty);
    assert(missing is None);
    let marker = first_heredoc_marker(line);
    assert(marker is Some ==> marker->Some_0 as int + 1 < line@.len());
    assert(marker is Some ==> line@[marker->Some_0 as int] == b'<'
        && line@[marker->Some_0 as int + 1] == b'<');
}

pub fn check_heredoc_delimiter_bounds(token: &[u8]) {
    let quoted: &[u8] = &[b'\'', b'X', b'\''];
    assert(quoted@ =~= seq![b'\'', b'X', b'\'']);
    assert(quoted@[0] == b'\'' && quoted@[2] == b'\'');
    let inner = heredoc_delimiter_bounds(quoted);
    assert(inner == (1, 2)); // checks heredoc_delimiter_bounds_rule with check_heredoc_delimiter_bounds in profile_commands_preserve_byte_and_heredoc_boundaries
    let lone: &[u8] = &[b'\''; 1];
    assert(lone@ =~= seq![b'\'']);
    let unchanged = heredoc_delimiter_bounds(lone);
    assert(unchanged == (0, 1));
    let bounds = heredoc_delimiter_bounds(token);
    assert(0 <= bounds.0 <= bounds.1 <= token@.len());
    assert(bounds.0 == 1 ==> token@[bounds.1 as int] == token@[0]);
}

pub fn check_heredoc_token_end(declaration: &[u8]) {
    let followed: &[u8] = &[b'A', b'\x0b', b'B', b'\t', b'C'];
    assert(followed@ =~= seq![b'A', b'\x0b', b'B', b'\t', b'C']);
    assert(followed@[0] == b'A' && followed@[1] == b'\x0b' && followed@[2] == b'B');
    assert(followed@[3] == b'\t' && followed@[4] == b'C');
    let token_end = heredoc_token_end(followed);
    assert(token_end == 3); // checks heredoc_token_end_rule with check_heredoc_token_end in profile_commands_preserve_byte_and_heredoc_boundaries
    let empty: &[u8] = &[];
    let empty_end = heredoc_token_end(empty);
    assert(empty_end == 0);
    let end = heredoc_token_end(declaration);
    assert(end <= declaration@.len());
    let ghost next = declaration@[end as int];
    assert(end < declaration@.len() ==>
        next == b' ' || next == b'\t' || next == b'\n' || next == b'\x0c' || next == b'\r');
}

pub fn check_heredoc_terminator(line: &[u8], delimiter: &[u8], strip_tabs: bool) {
    let tabbed: &[u8] = &[b'\t', b'X'];
    let token: &[u8] = &[b'X'; 1];
    assert(tabbed@ =~= seq![b'\t', b'X']);
    assert(token@ =~= seq![b'X']);
    assert(tabbed@[0] == b'\t' && tabbed@[1] == b'X' && token@[0] == b'X');
    let plain = matches_heredoc_terminator(tabbed, token, false);
    assert(!plain); // checks heredoc_terminator_rule with check_heredoc_terminator in profile_commands_preserve_byte_and_heredoc_boundaries
    let indented = matches_heredoc_terminator(tabbed, token, true);
    assert(indented);
    let result = matches_heredoc_terminator(line, delimiter, strip_tabs);
    assert(result ==> 0 < delimiter@.len() <= line@.len());
    assert(result && !strip_tabs ==> delimiter@.len() == line@.len());
}

pub fn check_complete_heredoc_pair(lines: &[HeredocLine<'_>]) {
    let token: &[u8] = &[b'X'; 1];
    let marker: &[u8] = &[b'<'; 2];
    assert(token@ =~= seq![b'X']);
    let reversed: &[HeredocLine<'_>] = &[
        HeredocLine { text: token, declaration: None },
        HeredocLine { text: marker, declaration: Some((token, false)) },
    ];
    assert(reversed@.len() == 2 && reversed@[0].declaration is None);
    let no_following_line = contains_heredoc_pair(reversed);
    assert(!no_following_line); // checks complete_heredoc_rule with check_complete_heredoc_pair in profile_commands_preserve_byte_and_heredoc_boundaries
    let ordered: &[HeredocLine<'_>] = &[
        HeredocLine { text: marker, declaration: Some((token, false)) },
        HeredocLine { text: token, declaration: None },
    ];
    assert(ordered@.len() == 2 && ordered@[0].declaration == Some((token, false)));
    assert(ordered@[1].text == token && token@[0] == b'X');
    assert(complete_heredoc_pair(ordered@, 0, 1));
    let finished = contains_heredoc_pair(ordered);
    assert(finished);
    let result = contains_heredoc_pair(lines);
    assert(result ==> lines@.len() >= 2);
}

pub fn check_runtime_image_syntax(valid: &str, uppercase: &str, sample: &str)
    requires
        valid.spec_bytes() =~= seq![b'm', b'@', b's', b'h', b'a', b'2', b'5', b'6', b':']
            + Seq::new(64, |i: int| b'a'),
        uppercase.spec_bytes() =~= seq![b'm', b'@', b's', b'h', b'a', b'2', b'5', b'6', b':', b'A']
            + Seq::new(63, |i: int| b'a'),
{
    assert(uppercase.spec_bytes()[9] == b'A');
    let broken = valid_runtime_image(uppercase);
    assert(!broken); // checks runtime_image_rule with check_runtime_image_syntax in runtime_image_uses_a_repository_and_a_lowercase_sha256_digest
    let ghost bytes = valid.spec_bytes();
    assert(bytes.subrange(1,9) =~= seq![b'@', b's', b'h', b'a', b'2', b'5', b'6', b':']);
    assert(forall|i: int| 9 <= i < 73 ==> #[trigger] bytes[i] == b'a');
    let accepted = valid_runtime_image(valid);
    assert(accepted);
    let result = valid_runtime_image(sample);
    assert(result ==> 73 <= sample.spec_bytes().len() <= 2120);
    assert(result ==> forall|i: int| sample.spec_bytes().len() as int - 64 <= i < sample.spec_bytes().len() ==>
        b'0' <= #[trigger] sample.spec_bytes()[i] <= b'9' || b'a' <= sample.spec_bytes()[i] <= b'f');
}

pub fn check_switch_version_advance(
    epoch: u128, revision: i64, expected_epoch: u128, expected_revision: i64,
) {
    let last = advance_switch_version(1, i64::MAX - 1, 1, i64::MAX - 1, 7u8);
    assert(last == Ok(i64::MAX)); // checks switch_version_advance_rule with check_switch_version_advance in operator::runtime_switch_change_fences_version_and_preserves_exact_diff
    let wrong_epoch = advance_switch_version(1, 4, 2, 4, 7u8);
    assert(wrong_epoch == Err(7));
    let wrong_revision = advance_switch_version(1, 4, 1, 5, 7u8);
    assert(wrong_revision == Err(7));
    let exhausted = advance_switch_version(1, i64::MAX, 1, i64::MAX, 7u8);
    assert(exhausted == Err(7));
    let result = advance_switch_version(epoch, revision, expected_epoch, expected_revision, 7u8);
    assert((result is Ok) <==> (epoch == expected_epoch && revision == expected_revision
        && 0 <= revision < i64::MAX));
    assert(result is Ok ==> result->Ok_0 as int == revision as int + 1);
    assert(result is Err ==> result == Err(7));
}

pub fn check_switch_entry_transition(default: bool, before: Option<bool>, after: Option<bool>) {
    let reset = switch_entry_transition(true, Some(false), None);
    assert(!reset.before_effective && reset.after_effective); // checks switch_entry_transition_rule with check_switch_entry_transition in operator::runtime_switch_change_fences_version_and_preserves_exact_diff
    assert(reset.before_override == Some(false) && reset.after_override is None);
    let set = switch_entry_transition(false, None, Some(true));
    assert(!set.before_effective && set.after_effective);
    assert(set.before_override is None && set.after_override == Some(true));
    let change = switch_entry_transition(default, before, after);
    assert(change.before_override == before && change.after_override == after);
    assert(before is None ==> change.before_effective == default);
    assert(after is None ==> change.after_effective == default);
    assert(before is Some ==> change.before_effective == before->Some_0);
    assert(after is Some ==> change.after_effective == after->Some_0);
}

pub fn check_switch_capability(granted: bool) {
    let denied = require_switch_capability(false, 4u8);
    assert(denied == Err(4)); // checks switch_capability_rule with check_switch_capability in operator::runtime_switch_write_checks_precede_the_store_call
    let allowed = require_switch_capability(true, 4u8);
    assert(allowed == Ok(()));
    let result = require_switch_capability(granted, 4u8);
    assert((result == Err(4)) <==> !granted);
}

pub fn check_switch_write_source(platform_source: Option<bool>) {
    let environment = admit_switch_write(Some(false), 5u8);
    assert(environment == Err(5)); // checks switch_write_source_rule with check_switch_write_source in operator::runtime_switch_write_checks_precede_the_store_call
    let disabled = admit_switch_write(None, 5u8);
    assert(disabled == Err(5));
    let enabled = admit_switch_write(Some(true), 5u8);
    assert(enabled == Ok(()));
    let result = admit_switch_write(platform_source, 5u8);
    assert((result == Err(5)) <==> (platform_source != Some(true)));
}

pub fn check_switch_read_install(installation: Result<u8, u8>, older_revision: bool) {
    let incompatible = switch_read_install_outcome(Err::<u8, u8>(9u8), false);
    assert(incompatible == Err(9)); // checks switch_read_install_rule with check_switch_read_install in operator::runtime_switch_read_uses_only_matching_authority_overrides
    let older = switch_read_install_outcome(Err::<u8, u8>(8u8), true);
    assert(older == Ok(()));
    let installed = switch_read_install_outcome(Ok::<u8, u8>(7u8), false);
    assert(installed == Ok(()));
    let result = switch_read_install_outcome(installation, older_revision);
    assert((result is Err) <==> (installation is Err && !older_revision));
    assert(result is Err ==> result->Err_0 == installation->Err_0);
}

pub fn check_switch_read_overrides(versions_match: bool, writes_enabled: bool, stored: u8) {
    let stale = switch_read_overrides(false, true, 7u8);
    assert(stale.0 is None && !stale.1); // checks switch_read_overrides_rule with check_switch_read_overrides in operator::runtime_switch_read_uses_only_matching_authority_overrides
    let current = switch_read_overrides(true, true, 7u8);
    assert(current.0 == Some(7) && current.1);
    let read_only = switch_read_overrides(true, false, 7u8);
    assert(read_only.0 == Some(7) && !read_only.1);
    let status = switch_read_overrides(versions_match, writes_enabled, stored);
    assert(status.1 <==> versions_match && writes_enabled);
    assert((status.0 == Some(stored)) <==> versions_match);
}

pub fn check_switch_row_uuid(bits: u128, input: &str, canonical: &str) {
    proof {
        reveal_strlit("abcd");
        reveal_strlit("ABCD");
    }
    let mixed = require_switch_row_uuid(1, "ABCD", "abcd", 4u8);
    assert(mixed == Err(4)); // checks switch_row_uuid_rule with check_switch_row_uuid in operator::runtime_switch_receipt_preserves_order_and_rejects_invalid_envelopes
    let nil = require_switch_row_uuid(0, "abcd", "abcd", 4u8);
    assert(nil == Err(4));
    let valid = require_switch_row_uuid(1, "abcd", "abcd", 4u8);
    assert(valid == Ok(()));
    let result = require_switch_row_uuid(bits, input, canonical, 4u8);
    assert(result is Ok ==> bits != 0 && input@ == canonical@);
}

pub fn check_stored_switch_version_fields(revision: i64, schema: i32, registry: i32) {
    let too_large = stored_switch_version_fields(0, 65_536, 1, 6u8);
    assert(too_large == Err(6)); // checks stored_switch_version_fields_rule with check_stored_switch_version_fields in operator::runtime_switch_receipt_preserves_order_and_rejects_invalid_envelopes
    let edge = stored_switch_version_fields(i64::MAX, 65_535, 0, 6u8);
    assert(edge == Ok((i64::MAX, 65_535, 0)));
    let fields = stored_switch_version_fields(revision, schema, registry, 6u8);
    assert(fields is Ok ==> fields->Ok_0.0 == revision
        && fields->Ok_0.1 as int == schema && fields->Ok_0.2 as int == registry);
    assert(fields is Ok ==> revision >= 0 && 0 <= schema <= 65_535 && 0 <= registry <= 65_535);
}

pub fn check_switch_row_envelope(matches: bool, time: i64) {
    let invalid_time = require_switch_row_envelope(true, -1, 6u8);
    assert(invalid_time == Err(6)); // checks switch_row_envelope_rule with check_switch_row_envelope in operator::runtime_switch_receipt_preserves_order_and_rejects_invalid_envelopes
    let valid = require_switch_row_envelope(true, 0, 6u8);
    assert(valid == Ok(()));
    let result = require_switch_row_envelope(matches, time, 6u8);
    assert((result is Ok) <==> matches && time >= 0);
}

pub fn check_switch_receipt_values(
    default: bool, before: Option<bool>, after: Option<bool>, before_effective: bool, after_effective: bool,
) {
    let wrong = switch_receipt_values_match(false, Some(true), None, true, true);
    assert(!wrong); // checks switch_receipt_values_rule with check_switch_receipt_values in operator::runtime_switch_receipt_rejects_incorrect_effective_values
    let correct = switch_receipt_values_match(false, Some(true), None, true, false);
    assert(correct);
    let result = switch_receipt_values_match(default, before, after, before_effective, after_effective);
    assert(result && before is None ==> before_effective == default);
    assert(result && after is None ==> after_effective == default);
}

pub fn check_switch_receipt_diff(count: usize, increasing: bool, exact: bool) {
    let out_of_order = require_switch_receipt_diff(2, false, true, 2u8);
    assert(out_of_order == Err(2)); // checks switch_receipt_diff_rule with check_switch_receipt_diff in operator::runtime_switch_receipt_preserves_order_and_rejects_invalid_envelopes
    let correct = require_switch_receipt_diff(1, true, true, 2u8);
    assert(correct == Ok(()));
    let result = require_switch_receipt_diff(count, increasing, exact, 2u8);
    assert((result is Ok) <==> count > 0 && increasing && exact);
}

pub fn check_switch_receipt_digest(digest: &[u8]) {
    let short = switch_receipt_digest_valid(b"0123456789ABCDEF");
    assert(!short); // checks switch_receipt_digest_rule with check_switch_receipt_digest in operator::runtime_switch_receipt_rejects_incorrect_effective_values
    let uppercase = [b'A'; 64];
    let allowed = switch_receipt_digest_valid(&uppercase);
    assert(allowed);
    let valid = switch_receipt_digest_valid(digest);
    assert(valid ==> digest@.len() == 64);
    assert(valid ==> forall|i: int| 0 <= i < 64 ==>
        b'0' <= #[trigger] digest@[i] <= b'9'
        || b'A' <= digest@[i] <= b'F' || b'a' <= digest@[i] <= b'f');
}

pub fn check_catalogue_label_from_text(value: &str) {
    proof {
        reveal_strlit("A");
        reveal_strlit("");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
        assert("A"@.drop_first() =~= Seq::<char>::empty());
    }
    let preferred = catalogue_label_from_text(Some("A"), Some("A"));
    assert(preferred is DisplayName); // checks catalogue_label_text_rule with check_catalogue_label_from_text in model_listing_sorts_selectable_ids_and_preserves_label_precedence
    let fallback = catalogue_label_from_text(Some(""), Some("A"));
    assert(fallback is ProviderName);
    let id = catalogue_label_from_text(Some(""), None);
    assert(id is Id);
    let name_only = catalogue_label_from_text(None, Some(value));
    assert(!(name_only is DisplayName));
}

pub fn check_trigger_pause_audit(current: bool, requested: bool, revision: u64) {
    let no_change = trigger_pause_audit(true, true, 12);
    assert(!no_change.write && no_change.revision == 12); // checks trigger_pause_audit_rule with check_trigger_pause_audit in operator::trigger_pause_does_audited_cas_or_records_an_unchanged_revision
    let resume = trigger_pause_audit(true, false, 12);
    assert(resume.write && resume.revision == 13 && resume.status@ == "running"@);
    let saturated = trigger_pause_audit(false, true, u64::MAX);
    assert(saturated.write && saturated.revision == u64::MAX && saturated.status@ == "paused"@);
    let plan = trigger_pause_audit(current, requested, revision);
    assert(plan.write <==> current != requested);
    assert(plan.revision >= revision);
    assert(plan.write && revision < u64::MAX ==> plan.revision == revision + 1);
    assert(!plan.write || revision == u64::MAX ==> plan.revision == revision);
}

pub fn check_switch_change() {
    let mut change = SwitchChangeFacts {
        has_set_values: true,
        reset_count: 3,
        distinct_reset_count: 2,
        has_inactive_keys: false,
        sets_and_resets_same_key: false,
        initializing: false,
        issue: Some(1),
    };
    let duplicate = switch_change_allowed(change);
    assert(!duplicate); // checks switch_change_rule with check_switch_change in operator::runtime_switch_command_validates_changes_and_orders_resets
    change.reset_count = 2;
    let accepted = switch_change_allowed(change);
    assert(accepted);
    change.sets_and_resets_same_key = true;
    let conflict = switch_change_allowed(change);
    assert(!conflict);
    change.sets_and_resets_same_key = false;
    change.issue = Some(0);
    let invalid_issue = switch_change_allowed(change);
    assert(!invalid_issue);
}

pub fn check_concurrency() {
    let first = concurrency_refusal(Some(4097), Some(0), Some(42));
    assert(first is Some && first->Some_0 is OrdinaryRelay); // checks concurrency_rule with check_concurrency in concurrency_validates_in_registration_order
    let second = concurrency_refusal(Some(4096), Some(0), Some(42));
    assert(second is Some && second->Some_0 is FilePreview);
    let third = concurrency_refusal(Some(4096), Some(8), Some(42));
    assert(third is Some && third->Some_0 is AgentOpen);
    let accepted = concurrency_refusal(Some(4096), Some(8), Some(41));
    assert(accepted is None);
}

pub fn check_settings() {
    let facts = SettingsFacts {
        checkpoint_seconds: 59, idle_seconds: 86_401, grace_valid: false,
        owner_limit: 65_536, visitor_limit: 65_536,
        sandbox_revision: 0, workspace_revision: 0, agent_revision: 0,
    };
    let result = settings_refusal(facts);
    assert(result is Some && result->Some_0 is CheckpointInterval); // checks settings_rule with check_settings in invalid_settings_report_the_first_exact_refusal
    let accepted = settings_refusal(SettingsFacts {
        checkpoint_seconds: 60, idle_seconds: 86_400, grace_valid: true,
        owner_limit: 65_535, visitor_limit: 65_535,
        sandbox_revision: 1, workspace_revision: 1, agent_revision: 1,
    });
    assert(accepted is None);
}

pub fn check_agent_open() {
    let bounded = agent_open_limit(8, 91);
    assert(bounded == 2); // checks agent_open_rule with check_agent_open in agent_opens_get_one_third_of_the_smaller_capacity
    let floor = agent_open_limit(0, 91);
    assert(floor == 1);
    let ceiling = agent_open_limit(1000, 1000);
    assert(ceiling == 41);
}

pub fn check_grace() {
    let unchanged = inactivity_grace(true, 900, true, 900, true);
    assert(unchanged is Preserve);
    let changed = inactivity_grace(true, 900, true, 1200, true);
    assert(changed is Start); // checks grace_rule with check_grace in operator::platform_edit_preserves_or_restarts_the_stored_grace
    let disabled = inactivity_grace(true, 900, false, 900, true);
    assert(disabled is Clear);
}

pub fn check_quota() {
    let lowered = effective_quota(10, Some(30), Some(20));
    assert(lowered == 20); // checks quota_rule with check_quota in owner_override_precedes_default_and_is_capped
    let selected = effective_quota(10, Some(30), None);
    assert(selected == 30);
    let inherited = effective_quota(10, None, None);
    assert(inherited == 10);
}

pub fn check_stored_quota() {
    let quota = SandboxQuotaOverride { revision: 9, limit: Some(30) };
    let capped = quota.effective_limit(10, Some(20));
    assert(capped == 20); // checks stored_quota_rule with check_stored_quota in owner_override_precedes_default_and_is_capped
    let selected = quota.effective_limit(10, Some(40));
    assert(selected == 30);
    let missing = SandboxQuotaOverride { revision: 19, limit: None };
    let inherited = missing.effective_limit(10, Some(40));
    assert(inherited == 10);
    let disabled = SandboxQuotaOverride { revision: 4, limit: Some(0) };
    let stopped = disabled.effective_limit(10, Some(40));
    assert(stopped == 0);
}

pub fn check_repository_visibility() {
    let private = repository_visible(true, false, false, true);
    assert(!private); // checks repository_visibility_rule with check_repository_visibility in operator::repository_visibility_refuses_before_requesting_a_reference
    let disabled = repository_visible(false, true, false, true);
    assert(!disabled);
    let strict = repository_visible(false, false, true, false);
    assert(!strict);
    let lenient = repository_visible(false, false, false, false);
    assert(lenient);
}

pub fn check_reference_visibility() {
    let inherited = profile_reference_readable(false, false, true, true);
    assert(inherited); // checks reference_visibility_rule with check_reference_visibility in inherited_profile_reference_precedes_retirement_and_visibility
    let retired = profile_reference_readable(true, true, true, false);
    assert(!retired);
    let same_owner = profile_reference_readable(true, false, false, false);
    assert(same_owner);
}

pub fn check_availability() {
    let count = availability_refusal(6, true, false);
    assert(count is Some && count->Some_0 is Count); // checks availability_rule with check_availability in invalid_warmup_count_precedes_private_visibility
    let private = availability_refusal(5, true, false);
    assert(private is Some && private->Some_0 is PublicRequired);
    let public = availability_refusal(5, true, true);
    assert(public is None);
}

pub fn check_switch_override() {
    let explicit = switch_override(Some(true), false);
    assert(explicit);
    let reset = switch_override(None, false);
    assert(!reset); // checks switch_override_rule with check_switch_override in operator::runtime_switch_receipt_rejects_incorrect_effective_values
}

pub fn check_profile_revision_identity(id: &str, revision: u32, stored_id: &str, stored_revision: u32) {
    let wrong_revision = profile_revision_identity_matches("a", 2, "a", 1);
    assert(!wrong_revision); // checks profile_revision_identity_rule with check_profile_revision_identity in operator::profile_reference_identity_precedes_digest_validation
    let matching = profile_revision_identity_matches("a", 1, "a", 1);
    assert(matching);
    let result = profile_revision_identity_matches(id, revision, stored_id, stored_revision);
    assert(result <==> id@ == stored_id@ && revision == stored_revision);
}

pub fn check_profile_reference_digest_client(actual: &str, expected: &str) {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
    }
    let corrupt = check_profile_reference_digest("a", "b");
    assert(corrupt is Err && corrupt->Err_0@ == "profile reference digest disagrees"@); // checks profile_reference_digest_rule with check_profile_reference_digest_client in operator::profile_reference_identity_precedes_digest_validation
    let valid = check_profile_reference_digest("a", "a");
    assert(valid == Ok(()));
    let result = check_profile_reference_digest(actual, expected);
    assert((result == Ok(())) <==> actual@ == expected@);
}

pub fn check_inherited_profile_evidence(parent: &str, id: &str, revision: u32) {
    proof {
        reveal_strlit("parent");
        reveal_strlit("source");
    }
    let previous = inherited_profile_evidence_matches("parent", Some(("source", 7)), "source", 8);
    assert(!previous); // checks inherited_profile_evidence_rule with check_inherited_profile_evidence in operator::profile_reference_identity_precedes_digest_validation
    let source = inherited_profile_evidence_matches("parent", Some(("source", 7)), "source", 7);
    assert(source);
    let own = inherited_profile_evidence_matches("parent", None, "parent", 8);
    assert(own);
    let result = inherited_profile_evidence_matches(parent, None, id, revision);
    assert(result <==> parent@ == id@);
}

pub fn check_profile_cursor(next: Option<u8>, repeated: bool) {
    let looped = profile_revision_cursor(Some(3u8), true);
    assert(looped is Err && looped->Err_0@ == "profile revision cursor repeated"@); // checks profile_cursor_rule with check_profile_cursor in operator::profile_reference_reads_stop_at_visibility_and_repeated_cursors
    let forward = profile_revision_cursor(Some(3u8), false);
    assert(forward == Ok(Some(3)));
    let result = profile_revision_cursor(next, repeated);
    assert((result is Err) <==> next is Some && repeated);
    assert(result is Ok ==> result == Ok(next));
}

pub fn check_marketplace_enabled(enabled: bool) {
    let closed = require_marketplace_enabled(false, 4u8);
    assert(closed == Err(4)); // checks marketplace_enabled_rule with check_marketplace_enabled in operator::marketplace_fork_checks_rollout_before_calling_the_store
    let open = require_marketplace_enabled(true, 4u8);
    assert(open == Ok(()));
    let result = require_marketplace_enabled(enabled, 4u8);
    assert((result == Ok(())) <==> enabled);
}

pub fn check_marketplace_trust(digest: &str, confirmed: Option<&str>) {
    proof {
        reveal_strlit("p");
        reveal_strlit("c");
        reveal_strlit("first");
        reveal_strlit("other");
    }
    let changed = marketplace_trust("p", "c", true, "first", Some("other"));
    assert(changed is Err && changed->Err_0@ == "first"@); // checks marketplace_trust_rule with check_marketplace_trust in cross_owner_effects_require_confirmation_for_the_exact_revision
    let exact = marketplace_trust("p", "c", true, "first", Some("first"));
    assert(exact == Ok(Some("first")));
    let owner = marketplace_trust("p", "p", true, "first", None);
    assert(owner == Ok(None));
    let result = marketplace_trust("p", "c", true, digest, confirmed);
    assert(result is Err ==> result->Err_0@ == digest@);
    assert(result is Ok ==> result == Ok(Some(digest)));
}

pub fn check_owner_quota_preflight(owner: &str, revision: Option<u64>, store: Option<u8>) {
    proof {
        reveal_strlit("A");
        reveal_strlit(" A");
        reveal_with_fuel(vstd::utf8::encode_utf8, 3);
        assert("A"@.drop_first() =~= Seq::<char>::empty());
    }
    let too_high = owner_quota_preflight("A", Some(9_007_199_254_740_991), Some(7u8));
    assert(too_high == Err(OwnerQuotaRefusal::InvalidRevision)); // checks owner_quota_preflight_rule with check_owner_quota_preflight in operator::owner_quota_preflight_orders_refusals_before_store_and_audit
    let last = owner_quota_preflight("A", Some(9_007_199_254_740_990), Some(7u8));
    assert(last == Ok(7));
    let wrong = owner_quota_preflight(" A", Some(u64::MAX), None::<u8>);
    assert(wrong == Err(OwnerQuotaRefusal::InvalidOwner));
    let unavailable = owner_quota_preflight("A", None, None::<u8>);
    assert(unavailable == Err(OwnerQuotaRefusal::StoreUnavailable));
    let admitted = owner_quota_preflight(owner, revision, store);
    assert(admitted is Ok ==> store == Some(admitted->Ok_0));
    assert(admitted is Ok && revision is Some ==> revision->Some_0 < 9_007_199_254_740_991);
}

pub fn check_owner_quota_default(raw: u32) {
    let refused = owner_quota_default(65_536);
    assert(refused is Err && refused->Err_0@ == "Invalid Sandbox limit"@); // checks owner_quota_default_rule with check_owner_quota_default in operator::owner_quota_preflight_orders_refusals_before_store_and_audit
    let last = owner_quota_default(65_535);
    assert(last == Ok(65_535));
    let result = owner_quota_default(raw);
    assert((result is Ok) <==> raw <= 65_535);
    assert(result is Ok ==> result->Ok_0 as int == raw);
}

pub fn check_owner_quota_operation(change: Option<(u64, Option<u16>)>) {
    let edit = owner_quota_operation(Some((7, Some(3))));
    assert(edit == (OwnerQuotaOperation::Change { revision: 7, limit: Some(3) })); // checks owner_quota_operation_rule with check_owner_quota_operation in operator::owner_quota_preflight_orders_refusals_before_store_and_audit
    let view = owner_quota_operation(None);
    assert(view is Read);
    let result = owner_quota_operation(change);
    assert((result is Read) <==> change is None);
}

pub fn check_settings_edit_revision(actual: u64, expected: u64) {
    let stale = settings_edit_revision(4, 3);
    assert(stale == Err((3, 4))); // checks settings_edit_revision_rule with check_settings_edit_revision in operator::stale_settings_edit_refuses_before_calling_merge
    let matching = settings_edit_revision(4, 4);
    assert(matching == Ok(()));
    let result = settings_edit_revision(actual, expected);
    assert((result is Ok) <==> actual == expected);
    assert(result is Err ==> result->Err_0 == (expected, actual));
}

pub fn check_budget_sub_rollout(foundation: bool, feature: bool) {
    let early = budget_sub_rollout_enabled(false, true);
    assert(!early); // checks budget_sub_rollout_rule with check_budget_sub_rollout in operator::budget_write_admission_requires_the_rollout_gates
    let ready = budget_sub_rollout_enabled(true, true);
    assert(ready);
    let actual = budget_sub_rollout_enabled(foundation, feature);
    assert(actual <==> foundation && feature);
}

pub fn check_platform_validation_order(
    concurrency: Option<ConcurrencyRefusal>, invalid_budget: bool, settings: Option<SettingsRefusal>,
) {
    let first = platform_validation_order(Some(ConcurrencyRefusal::AgentOpen), true, Some(SettingsRefusal::GraceTimestamp));
    assert(first == Some(PlatformValidationRefusal::Concurrency(ConcurrencyRefusal::AgentOpen))); // checks platform_validation_order_rule with check_platform_validation_order in platform_validation_orders_concurrency_budget_and_grace
    let next = platform_validation_order(None, true, Some(SettingsRefusal::GraceTimestamp));
    assert(next == Some(PlatformValidationRefusal::Budget));
    let cleared = platform_validation_order(None, false, None);
    assert(cleared is None);
    let result = platform_validation_order(concurrency, invalid_budget, settings);
    assert((result is None) <==> concurrency is None && !invalid_budget && settings is None);
}

pub fn check_grace_timestamp(parsed: Option<bool>) {
    let absent = grace_timestamp_admissible(None);
    assert(absent); // checks grace_timestamp_rule with check_grace_timestamp in platform_validation_orders_concurrency_budget_and_grace
    let invalid = grace_timestamp_admissible(Some(false));
    assert(!invalid);
    let valid = grace_timestamp_admissible(Some(true));
    assert(valid);
    let result = grace_timestamp_admissible(parsed);
    assert(result <==> parsed != Some(false));
}

pub fn check_budget_required_policies(enabled: bool, platform: bool, default: bool, owners: usize) {
    let absent_platform = budget_has_required_policies(true, false, true, 1);
    assert(!absent_platform); // checks budget_required_policies_rule with check_budget_required_policies in budget_settings_preserve_completeness_uniqueness_and_limits
    let only_platform = budget_has_required_policies(true, true, false, 0);
    assert(!only_platform);
    let one_owner = budget_has_required_policies(true, true, false, 1);
    assert(one_owner);
    let result = budget_has_required_policies(enabled, platform, default, owners);
    assert(enabled && result ==> platform && (default || owners > 0));
}

pub fn check_budget_model_count(count: usize) {
    let too_many = budget_model_count_allowed(65);
    assert(!too_many); // checks budget_model_count_rule with check_budget_model_count in budget_settings_preserve_completeness_uniqueness_and_limits
    let last = budget_model_count_allowed(64);
    assert(last);
    let result = budget_model_count_allowed(count);
    assert(result <==> count <= 64);
}

pub fn check_budget_owner_count(count: usize) {
    let too_many = budget_owner_count_allowed(1025);
    assert(!too_many); // checks budget_owner_count_rule with check_budget_owner_count in budget_settings_preserve_completeness_uniqueness_and_limits
    let last = budget_owner_count_allowed(1024);
    assert(last);
    let result = budget_owner_count_allowed(count);
    assert(result <==> count <= 1024);
}

pub fn check_id_already_seen(previous: &[&str], id: &str) {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
    }
    let ids: &[&str] = &["a"; 1];
    assert(ids@[0]@ == "a"@ && ids@.len() == 1);
    let absent = id_already_seen(ids, "b");
    assert(!absent); // checks id_already_seen_rule with check_id_already_seen in budget_settings_preserve_completeness_uniqueness_and_limits
    let duplicate = id_already_seen(ids, "a");
    assert(duplicate);
    let result = id_already_seen(previous, id);
    assert(result ==> previous@.len() > 0);
}

pub fn check_catalogue_ids(ids: &[&str]) {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
        assert("a"@.drop_first() =~= Seq::<char>::empty());
        assert("b"@.drop_first() =~= Seq::<char>::empty());
    }
    let duplicate: &[&str] = &["a"; 2];
    assert(duplicate@[0]@ == duplicate@[1]@);
    let refused = catalogue_ids_valid(duplicate);
    assert(!refused); // checks catalogue_ids_rule with check_catalogue_ids in model_listing_sorts_selectable_ids_and_preserves_label_precedence
    let distinct: &[&str] = &["a", "b"];
    assert(distinct@[0]@ == "a"@ && distinct@[1]@ == "b"@);
    let accepted = catalogue_ids_valid(distinct);
    assert(accepted);
    let result = catalogue_ids_valid(ids);
    assert(result ==> ids@.len() <= 1000);
    assert(result ==> forall|i: int, j: int| #![trigger ids@[i], ids@[j]]
        0 <= i < j < ids@.len() ==> ids@[i]@ != ids@[j]@);
}

pub fn check_budget_owner_id(owner: &str) {
    proof {
        reveal_strlit("\u{2003}");
        reveal_strlit("a");
        assert("a"@.len() == 1 && "a"@[0] == 'a');
        assert(!"a"@[0].is_whitespace());
        assert(exists|i: int| 0 <= i < "a"@.len() && !(#[trigger] "a"@[i]).is_whitespace());
    }
    let blank = budget_owner_id_valid("\u{2003}");
    assert(!blank); // checks budget_owner_id_rule with check_budget_owner_id in budget_settings_preserve_completeness_uniqueness_and_limits
    let valid = budget_owner_id_valid("a");
    assert(valid);
    let result = budget_owner_id_valid(owner);
    assert(result ==> owner@.len() > 0);
}

pub fn check_scanner_version() {
    let exact = scanner_version_allowed(0, true);
    assert(exact); // checks scanner_version_rule with check_scanner_version in operator::scanner_version_requires_a_successful_pinned_binary_response
    let nonzero = scanner_version_allowed(1, true);
    assert(!nonzero);
    let wrong = scanner_version_allowed(0, false);
    assert(!wrong);
}

pub fn check_range_start() {
    let at_limit = activity_range_start(Some(13), Some(13));
    assert(matches!(at_limit, RangeStart::Before(13))); // checks range_start_rule with check_range_start in activity_bson_retains_key_order_and_exclusive_cursor_precedence
    let below = activity_range_start(Some(12), Some(13));
    assert(below is Cursor);
    let absent = activity_range_start(None, None);
    assert(absent is Unbounded);
}

pub fn check_range_bound() {
    let audit = activity_range_bound(i64::MIN, true);
    assert(audit.millis == i64::MIN && audit.append_action_max); // checks range_bound_rule with check_range_bound in activity_bson_retains_key_order_and_exclusive_cursor_precedence
    let global = activity_range_bound(i64::MAX, false);
    assert(global.millis == i64::MAX && !global.append_action_max);
}

pub fn check_attribution() {
    let same = attribution_applies(2, 2);
    assert(same); // checks attribution_rule with check_attribution in settings_bson_masks_stale_attribution_and_has_a_separate_open_limit
    let old = attribution_applies(2, 1);
    assert(!old);
}

pub fn check_stored_settings_revision(revision: i64) {
    let initial = stored_settings_revision(0);
    assert(initial == Some(0)); // checks stored_settings_revision_rule with check_stored_settings_revision in settings_bson_masks_stale_attribution_and_has_a_separate_open_limit
    let negative = stored_settings_revision(-1);
    assert(negative is None);
    let last = stored_settings_revision(i64::MAX);
    assert(last == Some(9_223_372_036_854_775_807));
    let result = stored_settings_revision(revision);
    assert(result is None <==> revision < 0);
    assert(result is Some ==> result->Some_0 as int == revision as int);
}

pub fn check_initial_cap() {
    let opted_in = initial_visitor_cap(true, 1);
    assert(opted_in == 2); // checks visitor_cap_rule with check_initial_cap in platform_bootstrap_only_changes_the_initial_visitor_cap
    let regular = initial_visitor_cap(false, 1);
    assert(regular == 1);
}

pub fn check_skill_id(id: &[u8]) {
    let actual = skill_id(id);
    assert(actual == (1 <= id@.len() <= 64 && forall|i: int| 0 <= i < id@.len() ==> (48 <= #[trigger] id@[i] <= 57 || 65 <= id@[i] <= 90 || 97 <= id@[i] <= 122 || id@[i] == 45 || id@[i] == 95))); // checks skill_id_rule with check_skill_id in skill_ids_use_the_catalogue_alphabet
}

pub fn check_release_separator(bytes: &[u8]) {
    let index = release_separator(bytes);
    assert(0 <= index <= bytes.len() && (index < bytes.len() ==> bytes@[index as int] == 46) && forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] != 46); // checks first_dot with check_release_separator in release_keys_use_canonical_decimal_components
}

pub fn check_release_component(bytes: &[u8])
    requires bytes@ =~= seq![49u8, 48u8, 50u8]
{
    let key = release_component(bytes, 0, 3);
    proof! {
        assert(bytes@.subrange(0, 3) =~= seq![49u8, 48u8, 50u8]);
        reveal_with_fuel(decimal_value, 4);
    }
    assert(key == Some(102)); // checks canonical_decimal with check_release_component in release_keys_use_canonical_decimal_components
}

pub fn check_release_key(bytes: &[u8])
    requires bytes@ =~= seq![51u8, 46u8, 49u8, 57u8, 48u8]
{
    let key = release_key(bytes);
    proof! {
        assert(bytes@.subrange(0, 1) =~= seq![51u8]);
        assert(bytes@.subrange(2, 5) =~= seq![49u8, 57u8, 48u8]);
        assert(release_spelling(bytes@, 1));
        assert forall|dot: int| #[trigger] release_spelling(bytes@, dot) implies dot == 1 by {
            assert(bytes@[dot] == b'.');
            assert(0 < dot < 4);
            if dot == 2 || dot == 3 {
                assert(bytes@[dot] != b'.');
            }
        }
        reveal_with_fuel(decimal_value, 5);
    }
    assert(key == Some((3, 190))); // checks release_key_rule with check_release_key in release_keys_use_canonical_decimal_components
}

pub fn check_period() {
    let actual = period(Some(7), Some(7));
    assert(actual.is_none());
    let other = period(Some(7), Some(8));
    assert(other == Some((7, 8))); // checks period_rule as period with check_period in budget_levels_preserve_order_rounding_and_reserve
}

pub fn check_spend_levels() {
    let actual = spend_levels(101, 80, 90, 4, 3);
    assert(actual == Some((80, 90, 83))); // checks spend_levels_rule as spend_levels with check_spend_levels in budget_levels_preserve_order_rounding_and_reserve
    let other = spend_levels(100, 80, 90, 90, 0);
    assert(other.is_none());
}


pub fn check_catalogue_label() {
    let preferred = catalogue_label(true, true);
    assert(preferred is DisplayName); // checks catalogue_label_rule with check_catalogue_label in model_listing_sorts_selectable_ids_and_preserves_label_precedence
    let secondary = catalogue_label(false, true);
    assert(secondary is ProviderName);
    let absent = catalogue_label(false, false);
    assert(absent is Id);
}

pub fn check_catalogue_size() {
    let last = catalogue_size_allowed(1000);
    assert(last); // checks catalogue_size_rule with check_catalogue_size in model_listing_count_includes_unselectable_rows
    let first = catalogue_size_allowed(1001);
    assert(!first);
}

pub fn check_catalogue_http_status(status: u16) {
    let wrong = catalogue_http_status_allowed(201);
    assert(!wrong); // checks catalogue_http_status_rule with check_catalogue_http_status in catalogue_http::catalogue_fetch_preserves_exact_http_status
    let correct = catalogue_http_status_allowed(200);
    assert(correct);
    let admitted = catalogue_http_status_allowed(status);
    assert(admitted <==> status == 200);
}

pub fn check_settings_fence(matched: u64) {
    let missing = settings_fence_matched(0);
    assert(!missing); // checks settings_fence_rule with check_settings_fence in settings_fence_requires_one_match
    let singleton = settings_fence_matched(1);
    assert(singleton);
    let multiple = settings_fence_matched(2);
    assert(!multiple);
    let admitted = settings_fence_matched(matched);
    assert(admitted <==> matched == 1);
}

pub fn check_settings_concurrency_observation(
    current: u64, retained: ConcurrencySettings, revision: u64, observed: ConcurrencySettings,
) {
    let initial = ConcurrencySettings {
        ordinary_relay_requests: Some(7),
        file_preview_concurrency: Some(5),
        agent_open_concurrency: Some(12),
    };
    let changed = ConcurrencySettings {
        ordinary_relay_requests: Some(7),
        file_preview_concurrency: Some(5),
        agent_open_concurrency: Some(3),
    };
    let mut snapshot = (3, initial);
    let replayed = observe_settings_concurrency(&mut snapshot, 3, changed);
    assert(!replayed); // checks settings_concurrency_observation_rule with check_settings_concurrency_observation in settings_concurrency_watch_preserves_revision_and_notification
    assert(snapshot.0 == 3 && snapshot.1.agent_open_concurrency == Some(12));

    let older = observe_settings_concurrency(&mut snapshot, 2, changed);
    assert(!older);
    assert(snapshot.0 == 3 && snapshot.1.agent_open_concurrency == Some(12));

    let silent = observe_settings_concurrency(&mut snapshot, 4, initial);
    assert(!silent);
    assert(snapshot.0 == 4);

    let notify = observe_settings_concurrency(&mut snapshot, 5, changed);
    assert(notify);
    assert(snapshot.0 == 5 && snapshot.1.agent_open_concurrency == Some(3));

    let mut snapshot = (current, retained);
    let notify = observe_settings_concurrency(&mut snapshot, revision, observed);
    let ghost newer = revision > current;
    assert(snapshot.0 == if newer { revision } else { current });
    assert(snapshot.1.ordinary_relay_requests
        == if newer { observed.ordinary_relay_requests } else { retained.ordinary_relay_requests });
    assert(snapshot.1.file_preview_concurrency
        == if newer { observed.file_preview_concurrency } else { retained.file_preview_concurrency });
    assert(snapshot.1.agent_open_concurrency
        == if newer { observed.agent_open_concurrency } else { retained.agent_open_concurrency });
    assert(notify <==> newer && (
        retained.ordinary_relay_requests != observed.ordinary_relay_requests
        || retained.file_preview_concurrency != observed.file_preview_concurrency
        || retained.agent_open_concurrency != observed.agent_open_concurrency));
}

pub fn check_catalogue_http_length(advertised: Option<u64>) {
    let oversized = catalogue_http_length_allowed(Some(1_048_577));
    assert(!oversized); // checks catalogue_http_length_rule with check_catalogue_http_length in catalogue_http::catalogue_fetch_enforces_advertised_and_streamed_bounds
    let exact = catalogue_http_length_allowed(Some(1_048_576));
    assert(exact);
    let unknown = catalogue_http_length_allowed(None);
    assert(unknown);
    let admitted = catalogue_http_length_allowed(advertised);
    assert(admitted && advertised is Some ==> advertised->Some_0 <= 1_048_576);
}

pub fn check_catalogue_http_chunk(buffered: usize, incoming: usize) {
    let oversized = catalogue_http_chunk_allowed(1_048_576, 1);
    assert(!oversized); // checks catalogue_http_chunk_rule with check_catalogue_http_chunk in catalogue_http::catalogue_fetch_enforces_advertised_and_streamed_bounds
    let exact = catalogue_http_chunk_allowed(1_048_575, 1);
    assert(exact);
    let overflow = catalogue_http_chunk_allowed(usize::MAX, 1);
    assert(!overflow);
    let admitted = catalogue_http_chunk_allowed(buffered, incoming);
    assert(admitted <==> buffered as int + incoming as int <= 1_048_576);
}

pub fn check_catalogue_text(value: &str) {
    proof {
        reveal_strlit("a\u{80}b");
        reveal_strlit(" x");
        reveal_strlit("A");
        assert("a\u{80}b"@[1] == '\u{80}');
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
        assert("A"@.drop_first() =~= Seq::<char>::empty());
    }
    let control = catalogue_text_valid("a\u{80}b");
    assert(!control); // checks catalogue_text_rule with check_catalogue_text in model_catalogue_preserves_utf8_and_control_boundaries
    let edged = catalogue_text_valid(" x");
    assert(!edged);
    let plain = catalogue_text_valid("A");
    assert(plain);
    let admitted = catalogue_text_valid(value);
    assert(admitted ==> (value@.len() > 0 && value.spec_bytes().len() <= 256));
}

pub fn check_profile_page_limit() {
    let first_refused = profile_page_limit_allowed(201);
    assert(!first_refused); // checks profile_page_limit_rule with check_profile_page_limit in operator::profile_pagination_preserves_bounds_and_cursor_precedence
    let upper = profile_page_limit_allowed(200);
    assert(upper);
    let lower = profile_page_limit_allowed(1);
    assert(lower);
    let zero = profile_page_limit_allowed(0);
    assert(!zero);
}

pub fn check_profile_page_has_next() {
    let exact = profile_page_has_next(2, 2);
    assert(!exact); // checks profile_page_has_next_rule with check_profile_page_has_next in operator::profile_pagination_preserves_bounds_and_cursor_precedence
    let more = profile_page_has_next(3, 2);
    assert(more);
    let empty = profile_page_has_next(0, 1);
    assert(!empty);
}

pub fn check_draft_version() {
    let same = draft_version_allowed(4, 4, 4);
    assert(!same); // checks draft_version_rule with check_draft_version in operator::draft_saves_require_the_next_version_and_refuse_overflow
    let next = draft_version_allowed(4, 4, 5);
    assert(next);
    let stale = draft_version_allowed(4, 3, 4);
    assert(!stale);
    let skipped = draft_version_allowed(4, 4, 6);
    assert(!skipped);
    let last = draft_version_allowed(u64::MAX - 1, u64::MAX - 1, u64::MAX);
    assert(last);
    let overflow = draft_version_allowed(u64::MAX, u64::MAX, 0);
    assert(!overflow);
}

pub fn check_switch_change_id(epoch: u128, operation_id: u128) {
    let missing_epoch = switch_change_id_allowed(0, 2);
    assert(!missing_epoch); // checks switch_change_id_rule with check_switch_change_id in operator::runtime_switch_change_ids_reject_only_nil_values
    let missing_operation = switch_change_id_allowed(1, 0);
    assert(!missing_operation);
    let high_bits = switch_change_id_allowed(0x8000_0000_0000_0000_0000_0000_0000_0000, u128::MAX);
    assert(high_bits);
    let accepted = switch_change_id_allowed(epoch, operation_id);
    assert((epoch == 0 || operation_id == 0) <==> !accepted);
}

pub fn check_switch_history_request(epoch: u128, limit: u32) {
    let empty = switch_history_request_allowed(1, 0);
    assert(!empty); // checks switch_history_request_rule with check_switch_history_request in operator::runtime_switch_history_requires_both_capabilities_and_bounds
    let nil = switch_history_request_allowed(0, 1);
    assert(!nil);
    let maximum = switch_history_request_allowed(1, 100);
    assert(maximum);
    let oversized = switch_history_request_allowed(1, 101);
    assert(!oversized);
    let accepted = switch_history_request_allowed(epoch, limit);
    assert(accepted <==> (epoch != 0 && 1 <= limit <= 100));
}

pub fn check_switch_history_admission(configure: bool, read_activity: bool, epoch: u128, limit: u32) {
    let unauthorized = admit_switch_history(true, false, 0, 0, 1u8, 2u8);
    assert(unauthorized == Err(1)); // checks switch_history_admission_rule with check_switch_history_admission in operator::runtime_switch_history_checks_before_calling_the_store
    let invalid_page = admit_switch_history(true, true, 1, 101, 1u8, 2u8);
    assert(invalid_page == Err(2));
    let accepted = admit_switch_history(true, true, 1, 100, 1u8, 2u8);
    assert(accepted == Ok(()));
    let result = admit_switch_history(configure, read_activity, epoch, limit, 1u8, 2u8);
    assert((result == Err(1)) <==> (!configure || !read_activity));
    assert((result == Err(2)) <==>
        (configure && read_activity && (epoch == 0 || limit == 0 || limit > 100)));
    assert((result == Ok(())) <==> (configure && read_activity && epoch != 0 && 1 <= limit <= 100));
}

pub fn check_profile_revision_successor() {
    let first = profile_revision_successor(None);
    assert(first == Some(1)); // checks profile_revision_successor_rule with check_profile_revision_successor in operator::profile_pagination_preserves_bounds_and_cursor_precedence
    let next = profile_revision_successor(Some(4));
    assert(next == Some(5));
    let last = profile_revision_successor(Some(u32::MAX - 1));
    assert(last == Some(u32::MAX));
    let overflow = profile_revision_successor(Some(u32::MAX));
    assert(overflow is None);
}

pub fn check_publication_summary(digest: &str, published_at: &str)
    requires digest@ != published_at@,
{
    let summary = cma_platform::profiles::store::PublishedProfileSummary::new(7, digest, published_at);
    assert(summary.revision == 7 && summary.digest@ == digest@ && summary.published_at@ == published_at@); // checks publication_summary_rule with check_publication_summary in operator::publication_summaries_preserve_each_revision_field
}

pub fn check_profile_metadata(blank: bool, name_bytes: usize, description_bytes: usize) {
    let name = profile_metadata_refusal(false, 81, 2001);
    assert(name is Some && name->Some_0 is Name); // checks profile_metadata_rule with check_profile_metadata in operator::profile_metadata_limits_utf8_bytes_and_prioritizes_name
    let blank_refusal = profile_metadata_refusal(true, 0, 0);
    assert(blank_refusal is Some && blank_refusal->Some_0 is Name);
    let description = profile_metadata_refusal(false, 80, 2001);
    assert(description is Some && description->Some_0 is Description);
    let accepted = profile_metadata_refusal(false, 80, 2000);
    assert(accepted is None);

    let result = profile_metadata_refusal(blank, name_bytes, description_bytes);
    assert((result is None) <==> (!blank && name_bytes <= 80 && description_bytes <= 2000));
    assert((result is Some && result->Some_0 is Name) <==> (blank || name_bytes > 80));
}

pub fn check_agent_model(bad: &str, model: &str, invalid: &str)
    requires
        bad.spec_bytes() =~= seq![b'g', b'p', b't', b'-', b'8', b'/'],
        model.spec_bytes() =~= seq![b'g', b'p', b't', b'-', b'0'],
        invalid.spec_bytes() =~= seq![b'g', b'p', b't', b'-', b'A'],
        bad@ != "codex-auto-review"@, invalid@ != "codex-auto-review"@,
{
    proof {
        assert(model.spec_bytes().take(4) =~= seq![b'g', b'p', b't', b'-']);
    }
    let refused = agent_model(bad);
    assert(!refused); // checks agent_model_rule with check_agent_model in model_listing_selects_only_the_documented_ids
    let review = agent_model("codex-auto-review");
    assert(review);
    let text = agent_model(model);
    assert(text);
    let missing_digit = agent_model(invalid);
    assert(!missing_digit);
}

pub fn check_catalogue_skill_id(id: &str, empty: &str)
    requires id.spec_bytes() =~= seq![65u8], empty.spec_bytes().len() == 0,
{
    let valid = valid_skill_id(id);
    assert(valid); // checks catalogue_skill_id_rule with check_catalogue_skill_id in skill_ids_use_the_catalogue_alphabet
    let invalid = valid_skill_id(empty);
    assert(!invalid);
}

pub fn check_catalogue_release_key(version: &str, empty: &str)
    requires version.spec_bytes() =~= seq![48u8, 46u8, 48u8], empty.spec_bytes().len() == 0,
{
    let key = catalogue_release_key(version);
    proof {
        let bytes = version.spec_bytes();
        assert(bytes.subrange(0, 1) =~= seq![48u8]);
        assert(bytes.subrange(2, 3) =~= seq![48u8]);
        assert(release_spelling(bytes, 1));
        reveal_with_fuel(decimal_value, 2);
    }
    assert(key == Some((0, 0))); // checks catalogue_release_key_rule with check_catalogue_release_key in release_keys_use_canonical_decimal_components
    let invalid = catalogue_release_key(empty);
    assert(invalid is None);
}

pub fn check_marketplace_visibility() {
    let active = marketplace_visible(true, false);
    assert(active); // checks marketplace_visibility_rule with check_marketplace_visibility in operator::marketplace_includes_only_public_unretired_profiles
    let private = marketplace_visible(false, false);
    assert(!private);
    let retired = marketplace_visible(true, true);
    assert(!retired);
}

pub fn check_budget_write() {
    let allowed = budget_write_allowed(true, true, false, true, true, false);
    assert(allowed); // checks budget_write_rule with check_budget_write in operator::budget_write_admission_requires_the_rollout_gates
    let denied = budget_write_allowed(false, true, true, true, true, false);
    assert(!denied);
}

pub fn check_budget_write_refusal(
    compatible: bool, request_compatible: bool, cloud_compatible: bool,
    includes_budget: bool, includes_requests: bool, includes_cloud: bool,
) {
    let foundation_missing = admit_budget_write(false, true, true, true, true, false, 3u8);
    assert(foundation_missing == Err(3)); // checks budget_write_refusal_rule with check_budget_write_refusal in operator::budget_write_admission_requires_the_rollout_gates
    let request_allowed = admit_budget_write(true, true, false, true, true, false, 3u8);
    assert(request_allowed == Ok(()));
    let cloud_blocked = admit_budget_write(true, true, false, true, false, true, 3u8);
    assert(cloud_blocked == Err(3));
    let result = admit_budget_write(
        compatible, request_compatible, cloud_compatible,
        includes_budget, includes_requests, includes_cloud, 3u8,
    );
    assert((result == Err(3)) <==>
        ((!compatible && (includes_budget || includes_requests || includes_cloud))
        || (includes_requests && !request_compatible)
        || (includes_cloud && !cloud_compatible)));
}


pub fn check_workspace_name(bytes: &[u8]) {
    let actual = workspace_name(bytes);
    assert(actual == (1 <= bytes@.len() <= 64 && alphanumeric(bytes@[0]) && forall|i:int| 0 < i < bytes@.len() ==> workspace_name_byte(#[trigger] bytes@[i]))); // checks workspace_name_rule with check_workspace_name in workspace_name_requires_an_ascii_letter_or_digit_first
}

pub fn check_model_connection() {
    let both = model_connection(false, true, true);
    assert(both is Managed); // checks model_connection_rule with check_model_connection in existing_grants_preserve_the_legacy_model_connection_until_replaced
    let old = model_connection(false, false, true);
    assert(old is LegacyManaged);
    let separate = model_connection(true, true, true);
    assert(separate is Subscription);
}

pub fn check_trust_confirmation() {
    let current = trust_confirmation(false, true, true);
    assert(current is Accepted); // checks trust_confirmation_rule with check_trust_confirmation in cross_owner_effects_require_confirmation_for_the_exact_revision
    let changed = trust_confirmation(false, true, false);
    assert(changed is MissingOrChanged);
    let owner = trust_confirmation(true, true, false);
    assert(owner is Unneeded);
}

pub fn check_change_revision() {
    let ordinary = change_revision(7);
    assert(ordinary == 8); // checks change_revision_rule with check_change_revision in operator::platform_edit_preserves_or_restarts_the_stored_grace
    let saturated = change_revision(u64::MAX);
    assert(saturated == u64::MAX);
}

pub fn check_agent_content() {
    let blank = agent_content_refusal(true, 33, 32_769, true);
    assert(blank is Some && blank->Some_0 is Model); // checks agent_content_rule with check_agent_content in agent_content_reports_the_first_invalid_field
    let too_many = agent_content_refusal(false, 33, 32_769, true);
    assert(too_many is Some && too_many->Some_0 is SkillCount);
    let valid = agent_content_refusal(false, 32, 32_768, false);
    assert(valid is None);
}

pub fn check_sandbox_capacity() {
    let bounds = SandboxBounds {
        min_cpu_millis: 100, max_cpu_millis: 8000, min_memory_mib: 128, max_memory_mib: 16384,
    };
    let refused = sandbox_capacity_refusal(bounds, SandboxCapacity {
        cpu_millis: 99, memory_mib: 16385, image_valid: false,
        max_workspaces: 0, max_agents: 17, workspace_profiles: 3, has_unpublished_reference: true,
    });
    assert(refused is Some && refused->Some_0 is Cpu); // checks sandbox_capacity_rule with check_sandbox_capacity in sandbox_capacity_reports_the_first_invalid_field
    let accepted = sandbox_capacity_refusal(SandboxBounds {
        min_cpu_millis: 100, max_cpu_millis: 8000, min_memory_mib: 128, max_memory_mib: 16384,
    }, SandboxCapacity {
        cpu_millis: 100, memory_mib: 16384, image_valid: true,
        max_workspaces: 1, max_agents: 16, workspace_profiles: 1, has_unpublished_reference: false,
    });
    assert(accepted is None);
}

fn example_policy() -> (policy: cma_platform::budget::BudgetPolicy)
    ensures
        policy.input_token_units == 2,
        policy.output_token_units == 3,
        policy.max_unobserved_units == 4,
        policy.turn_limit == 30,
        policy.usage_timeout_seconds == 10,
{
    cma_platform::budget::BudgetPolicy {
        owner_day_limit: 100,
        turn_limit: 30,
        max_calls_per_turn: 1,
        day_timezone: "UTC".to_string(),
        input_token_units: 2,
        output_token_units: 3,
        max_unobserved_units: 4,
        usage_timeout_seconds: 10,
    }
}

pub fn check_value_usage() {
    let policy = example_policy();
    let actual = policy.value_usage(2, 3);
    assert(actual == Ok(13)); // checks value_usage_rule as value_usage with check_value_usage in budget_value_and_headroom_preserve_exact_limits
}

pub fn check_budget_error_codes(error: cma_platform::budget::BudgetError) {
    use cma_platform::budget::BudgetError;

    let owner = BudgetError::OwnerExhausted.code();
    assert(owner@ == "owner_budget_exhausted"@); // checks budget_error_code_rule with check_budget_error_codes in budget_errors_preserve_client_codes
    let turn = BudgetError::TurnExhausted.code();
    assert(turn@ == "turn_budget_exhausted"@);
    let unavailable = BudgetError::Unavailable.code();
    let invalid = BudgetError::InvalidPolicy.code();
    assert(unavailable@ == "budget_unavailable"@ && invalid@ == unavailable@);
    let platform = BudgetError::PlatformExhausted.code();
    assert(platform@ == "platform_budget_exhausted"@);

    let code = error.code();
    assert((error is Unavailable || error is InvalidPolicy) ==> code@ == unavailable@);
}

pub fn check_turn_headroom() {
    let policy = example_policy();
    let actual = policy.require_turn_headroom(26);
    assert(actual == Err(cma_platform::budget::BudgetError::TurnExhausted)); // checks headroom_rule as turn_headroom with check_turn_headroom in budget_value_and_headroom_preserve_exact_limits
}

pub fn check_budget_policy_values() {
    let mut policy = example_policy();
    policy.turn_limit = 4;
    let actual = cma_platform::budget::values::policy_values_valid(&policy);
    assert(!actual); // checks policy_values_rule as policy_values with check_budget_policy_values in budget_policy_validates_policy_bounds_before_valuation
}

pub fn check_owner_budget(
    enabled: bool,
    selected_policy: Option<&cma_platform::budget::BudgetPolicy>,
    default_policy: Option<&cma_platform::budget::BudgetPolicy>,
) {
    use cma_platform::budget::values::select_owner_budget;

    let owner = example_policy();
    let mut default = example_policy();
    default.turn_limit = 60;
    let preferred = select_owner_budget(true, Some(&owner), Some(&default));
    assert(preferred is Some && preferred->Some_0.turn_limit == 30); // checks owner_budget_rule with check_owner_budget in budget_owner_override_precedes_the_enabled_default
    let fallback = select_owner_budget(true, None, Some(&default));
    assert(fallback is Some && fallback->Some_0.turn_limit == 60);
    let disabled = select_owner_budget(false, Some(&owner), Some(&default));
    assert(disabled is None);

    let selected = select_owner_budget(enabled, selected_policy, default_policy);
    assert(!enabled ==> selected is None);
    assert(enabled && selected_policy is Some ==> selected == selected_policy);
    assert(enabled && selected_policy is None ==> selected == default_policy);
}

pub fn check_request_quote() {
    let policy = example_policy();
    let fingerprint = [b'A'; 64];
    let actual = cma_platform::budget::values::quote_request(&policy, 7, true, 9, 3, &fingerprint);
    assert(actual == Ok(41)); // checks request_quote_rule as request_quote with check_request_quote in budget_quote_binds_model_fingerprint_and_token_units
}

pub fn check_request_model_policy(model_bytes: usize, trimmed: bool, overhead: u64) {
    use cma_platform::budget::{values::validate_request_model_policy, BudgetError};

    let over_limit = validate_request_model_policy(128, true, 1_048_577);
    assert(over_limit == Err(BudgetError::InvalidPolicy)); // checks request_model_policy_rule with check_request_model_policy in request_model_policy_preserves_name_and_overhead_bounds
    let maximum = validate_request_model_policy(128, true, 1_048_576);
    assert(maximum == Ok(()));
    let untrimmed = validate_request_model_policy(10, false, 1);
    assert(untrimmed == Err(BudgetError::InvalidPolicy));
    let no_model = validate_request_model_policy(0, true, 1);
    assert(no_model == Err(BudgetError::InvalidPolicy));

    let result = validate_request_model_policy(model_bytes, trimmed, overhead);
    assert((result == Ok(())) <==> (trimmed && 1 <= model_bytes <= 128 && 1 <= overhead <= 1_048_576));
}

pub fn check_budget_omission(
    enabled: bool, platform: bool, fallback: bool, owners: bool, requests: bool,
) {
    use cma_platform::budget::values::omit_budget_settings;

    let saved_requests = omit_budget_settings(false, false, false, false, true);
    assert(!saved_requests); // checks omit_budget_rule with check_budget_omission in budget_settings_wire_omits_only_an_empty_disabled_policy
    let empty_disabled = omit_budget_settings(false, false, false, false, false);
    assert(empty_disabled);
    let retained = omit_budget_settings(enabled, platform, fallback, owners, requests);
    assert((enabled || platform || fallback || owners || requests) <==> !retained);
}

pub fn check_cloud_policy() {
    let cloud = cma_platform::budget::CloudSpendPolicy { run_rate_units_per_day: 1, max_observation_age_seconds: 0 };
    let actual = cloud.validate();
    assert(actual == Err(cma_platform::budget::BudgetError::InvalidPolicy)); // checks cloud_policy_rule as cloud_policy with check_cloud_policy in budget_levels_preserve_order_rounding_and_reserve
}

pub fn check_platform_levels() {
    use cma_platform::budget::{PlatformBudgetPolicy, SpendLevels};
    let policy = PlatformBudgetPolicy {
        period_cap: 101, period_start: String::new(), period_end: String::new(),
        warning_percent: 80, stop_percent: 90, protected_reserve: 4,
        lag_allowance: 3, cloud: None,
    };
    let actual = policy.levels();
    assert(actual == Ok(SpendLevels { warning: 80, stop: 90, disposable: 83 })); // checks platform_levels_rule as platform_levels with check_platform_levels in budget_levels_preserve_order_rounding_and_reserve
}

pub fn check_platform_values() {
    use cma_platform::budget::{platform::validate_platform_values, BudgetError, PlatformBudgetPolicy};
    let policy = PlatformBudgetPolicy {
        period_cap: 101, period_start: String::new(), period_end: String::new(),
        warning_percent: 90, stop_percent: 90, protected_reserve: 4, lag_allowance: 3, cloud: None,
    };
    let actual = validate_platform_values(&policy);
    assert(actual == Err(BudgetError::InvalidPolicy)); // checks platform_values_rule as platform_values with check_platform_values in budget_levels_preserve_order_rounding_and_reserve
}

pub fn check_stored_concurrency_settings(grouped: ConcurrencySettings, open_limit: Option<u16>) {
    let retained = ConcurrencySettings {
        ordinary_relay_requests: Some(7),
        file_preview_concurrency: Some(5),
        agent_open_concurrency: Some(12),
    };
    let with_limit = stored_concurrency_settings(retained, Some(3));
    assert(with_limit.agent_open_concurrency == Some(3)); // checks stored_concurrency_settings_rule with check_stored_concurrency_settings in settings_concurrency_uses_the_grouped_limits_and_separate_open_limit
    assert(with_limit.ordinary_relay_requests == Some(7));
    assert(with_limit.file_preview_concurrency == Some(5));
    let without_limit = stored_concurrency_settings(retained, None);
    assert(without_limit.agent_open_concurrency is None);

    let actual = stored_concurrency_settings(grouped, open_limit);
    assert(actual.ordinary_relay_requests == grouped.ordinary_relay_requests);
    assert(actual.file_preview_concurrency == grouped.file_preview_concurrency);
    assert(actual.agent_open_concurrency == open_limit);
}


pub fn check_settings_write_revision(expected: u64, has_changes: bool) {
    let bootstrap = settings_write_revision(0, true);
    assert(bootstrap is Some && bootstrap->Some_0.upsert); // checks settings_write_revision_rule with check_settings_write_revision in settings_write::settings_write_pins_revision_filter_upsert_and_attribution
    assert(bootstrap->Some_0.expected == 0);
    assert(bootstrap->Some_0.attribution_revision == Some(1));
    let update = settings_write_revision(4, true);
    assert(update is Some && !update->Some_0.upsert);
    assert(update->Some_0.expected == 4);
    assert(update->Some_0.attribution_revision == Some(5));
    let last = settings_write_revision(9_223_372_036_854_775_807, false);
    assert(last is Some && last->Some_0.expected == i64::MAX);
    assert(last->Some_0.attribution_revision is None);
    let refused = settings_write_revision(9_223_372_036_854_775_808, true);
    assert(refused is None);

    let planned = settings_write_revision(expected, has_changes);
    assert((planned is Some) <==> expected <= 9_223_372_036_854_775_807);
    assert(planned is Some ==> planned->Some_0.expected as int == expected as int);
    assert(planned is Some ==> planned->Some_0.upsert == (expected == 0));
    assert(planned is Some ==> (planned->Some_0.attribution_revision is Some) == has_changes);
    assert(planned is Some && planned->Some_0.attribution_revision is Some ==>
        planned->Some_0.attribution_revision->Some_0 as int == expected as int + 1);
}


pub fn check_settings_readback_revision(stored: Option<u64>) {
    let absent = settings_readback_revision(None);
    assert(absent == 0); // checks settings_readback_revision_rule with check_settings_readback_revision in settings_read::settings_reads_preserve_absence_validation_and_revision_readback
    let current = settings_readback_revision(Some(5));
    assert(current == 5);
    let last = settings_readback_revision(Some(9_223_372_036_854_775_807));
    assert(last == 9_223_372_036_854_775_807);

    let actual = settings_readback_revision(stored);
    assert(stored is None ==> actual == 0);
    assert(stored is Some ==> actual == stored->Some_0);
}


pub fn check_catalogue_scope(has_public: bool, has_legacy: bool) {
    let both = catalogue_scope(true, true);
    assert(both == Some(CatalogueService::Public)); // checks catalogue_scope_rule with check_catalogue_scope in catalogue_credential_policy::catalogue_service_prefers_public_then_legacy_scope
    let legacy = catalogue_scope(false, true);
    assert(legacy == Some(CatalogueService::Legacy));
    let neither = catalogue_scope(false, false);
    assert(neither is None);

    let service = catalogue_scope(has_public, has_legacy);
    assert((service == Some(CatalogueService::Public)) == has_public);
    assert((service == Some(CatalogueService::Legacy)) == (!has_public && has_legacy));
    assert((service is None) == (!has_public && !has_legacy));
}

pub fn check_catalogue_credential_expiry(managed: bool, observation: Option<(u64, Option<u64>)>) {
    use CatalogueExpiryDecision::*;

    let at_expiry = catalogue_credential_expiry_decision(true, Some((10, Some(10))));
    assert(at_expiry == Expired); // checks catalogue_credential_expiry_rule with check_catalogue_credential_expiry in catalogue_credential_policy::catalogue_credential_expiry_refuses_at_the_retained_second
    let before = catalogue_credential_expiry_decision(true, Some((10, Some(9))));
    assert(before == Current);
    let after = catalogue_credential_expiry_decision(true, Some((10, Some(11))));
    assert(after == Expired);
    let before_epoch = catalogue_credential_expiry_decision(true, Some((0, None)));
    assert(before_epoch == Current);
    let missing = catalogue_credential_expiry_decision(true, None);
    assert(missing == InvalidEvidence);
    let unmanaged = catalogue_credential_expiry_decision(false, Some((0, Some(0))));
    assert(unmanaged == Unmanaged);

    let decision = catalogue_credential_expiry_decision(managed, observation);
    assert((decision == Unmanaged) == !managed);
    assert((decision == InvalidEvidence) == (managed && observation is None));
    assert(managed && observation is Some && observation->Some_0.1 is None
        ==> decision == Current);
    proof {
        if managed && observation is Some && observation->Some_0.1 is Some {
            let (expires_at, clock) = observation->Some_0;
            assert((decision == Expired) == (clock->Some_0 >= expires_at));
            assert((decision == Current) == (clock->Some_0 < expires_at));
        }
    }
}


pub fn check_profile_summary_scan_bounds(limit: u16) {
    let largest_page = profile_summary_scan_bounds(200);
    assert(largest_page == (201, 603)); // checks profile_summary_scan_rule with check_profile_summary_scan_bounds in profile_summary_query::profile_summary_query_preserves_owner_cursor_and_lookahead
    let single = profile_summary_scan_bounds(1);
    assert(single == (2, 6));
    let max_input = profile_summary_scan_bounds(u16::MAX);
    assert(max_input == (65_536, 196_608));

    let planned = profile_summary_scan_bounds(limit);
    assert(planned.0 as int == limit as int + 1);
    assert(planned.1 as int == 3 * (limit as int + 1));
}

pub fn check_summary_publication_row(previous: u8, lookahead: bool) {
    let lookahead_second = summary_publication_row(1, true);
    assert(lookahead_second matches Ok((2, SummaryPublicationRow::Lookahead))); // checks summary_publication_row_rule with check_summary_publication_row in profile_summary_reader::summary_rows_use_last_retained_id_and_check_lookahead_shape
    let latest = summary_publication_row(0, false);
    assert(latest matches Ok((1, SummaryPublicationRow::Latest)));
    let older = summary_publication_row(1, false);
    assert(older matches Ok((2, SummaryPublicationRow::Older)));
    let excess = summary_publication_row(2, true);
    assert(excess is Err && excess->Err_0@ == "profile summary revision is outside its source page"@);
    let result = summary_publication_row(previous, lookahead);
    assert(result.is_err() == (previous >= 2));
    if let Ok((count, action)) = result {
        assert(count as int == previous as int + 1);
        assert((action is Lookahead) == lookahead);
        assert((action is Latest) == (!lookahead && count == 1));
        assert((action is Older) == (!lookahead && count == 2));
    }
}

pub fn check_summary_publication_source(actual: Option<&str>, current: Option<&str>) {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
    }
    let absent = summary_publication_source(None, Some("a"));
    assert(absent is Err && absent->Err_0@ == "profile summary revision has the wrong source"@); // checks summary_publication_source_rule with check_summary_publication_source in profile_summary_reader::summary_rows_preserve_refusal_precedence_and_strict_order
    let match_id = summary_publication_source(Some("a"), Some("a"));
    assert(match_id is Ok);
    let missing = summary_publication_source(None, None);
    assert(missing is Ok);
    let wrong = summary_publication_source(Some("b"), Some("a"));
    assert(wrong is Err && wrong->Err_0@ == "profile summary revision has the wrong source"@);
    let result = summary_publication_source(actual, current);
    if let (Some(actual), Some(current)) = (actual, current) {
        assert(result.is_ok() == (actual@ == current@));
    }
    assert(actual.is_some() != current.is_some() ==> result.is_err());
}

pub fn check_summary_revision_order(previous: Option<u32>, revision: u32) {
    let equal = summary_revision_order(Some(7), 7);
    assert(equal is Err && equal->Err_0@ == "profile summary revisions are not newest first"@); // checks summary_revision_order_rule with check_summary_revision_order in profile_summary_reader::summary_rows_preserve_refusal_precedence_and_strict_order
    let descending = summary_revision_order(Some(7), 6);
    assert(descending is Ok);
    let initial = summary_revision_order(None, u32::MAX);
    assert(initial is Ok);
    let ascending = summary_revision_order(Some(7), 8);
    assert(ascending is Err && ascending->Err_0@ == "profile summary revisions are not newest first"@);
    let result = summary_revision_order(previous, revision);
    assert(previous is None ==> result.is_ok());
    if let Some(previous) = previous {
        assert(result.is_ok() == (revision < previous));
    }
}

pub fn check_summary_id_before(previous: &[u8], id: &[u8]) {
    let a: &[u8] = &[b'a'];
    let aa: &[u8] = &[b'a', b'a'];
    let z: &[u8] = &[b'z'];
    let prefix = summary_id_before(a, aa);
    assert(prefix); // checks summary_id_before_rule with check_summary_id_before in profile_summary_reader::summary_rows_preserve_refusal_precedence_and_strict_order
    let equal = summary_id_before(a, a);
    assert(!equal);
    let descending = summary_id_before(z, aa);
    assert(!descending);
    let ascending = summary_id_before(aa, z);
    assert(ascending);
    let result = summary_id_before(previous, id);
    assert(previous@ == id@ ==> !result);
    assert(previous@.len() > 0 && id@.len() > 0 && previous@[0] < id@[0] ==> result);
}

pub fn check_summary_profile_row(count: usize, limit: u16, actual: Option<&str>, owner: &str) {
    proof {
        reveal_strlit("other");
        reveal_strlit("owner");
    }
    let wrong_owner = summary_profile_row(1, 1, Some("other"), "owner");
    assert(wrong_owner is Err && wrong_owner->Err_0@ == "profile summary is outside its owner page"@); // checks summary_profile_row_rule with check_summary_profile_row in profile_summary_reader::summary_rows_preserve_refusal_precedence_and_strict_order
    let lookahead = summary_profile_row(1, 1, Some("owner"), "owner");
    assert(lookahead is Ok);
    let excess = summary_profile_row(2, 1, Some("owner"), "owner");
    assert(excess is Err && excess->Err_0@ == "profile summary is outside its owner page"@);
    let missing = summary_profile_row(0, 1, None, "owner");
    assert(missing is Err && missing->Err_0@ == "profile summary is outside its owner page"@);
    let result = summary_profile_row(count, limit, actual, owner);
    assert(result.is_ok() ==> count <= limit && actual.is_some() && actual->Some_0@ == owner@);
}

pub fn check_summary_page_end(items: Vec<u32>, ids: Vec<String>, limit: u16) {
    let mut rows = Vec::new();
    rows.push(10u32);
    rows.push(20u32);
    let mut keys = Vec::new();
    keys.push("retained".to_owned());
    keys.push("lookahead".to_owned());
    let (retained, cursor) = summary_page_end(rows, keys, 1);
    assert(cursor is Some && cursor->Some_0@ == "retained"@); // checks summary_page_end_rule with check_summary_page_end in profile_summary_reader::summary_rows_use_last_retained_id_and_check_lookahead_shape
    assert(retained@ == seq![10u32]);
    let (nothing, final_cursor) = summary_page_end(Vec::<u32>::new(), Vec::new(), 1);
    assert(nothing@.len() == 0 && final_cursor.is_none());

    let ghost original_rows = items@;
    let ghost original_ids = ids@;
    let (items, cursor) = summary_page_end(items, ids, limit);
    assert(original_rows.len() <= limit ==> items@ == original_rows && cursor.is_none());
    assert(original_rows.len() > limit ==> items@ == original_rows.drop_last());
    assert(original_rows.len() > limit && original_ids.len() >= 2
        ==> cursor == Some(original_ids[original_ids.len() - 2]));
}

pub fn check_retirement_write_match(matched: u64) {
    let none = retirement_write_matched(0);
    assert(!none); // checks retirement_write_match_rule with check_retirement_write_match in profile_retirement::owner_retirement_requires_a_single_match_or_existing_retired_row
    let one = retirement_write_matched(1);
    assert(one);
    let two = retirement_write_matched(2);
    assert(!two);
    let result = retirement_write_matched(matched);
    assert(result <==> matched == 1);
}

pub fn check_retirement_readback(retired_profile_exists: bool, not_found: u8) {
    let gone = confirm_retirement_readback(false, 71u8);
    assert(gone == Err(71)); // checks retirement_readback_rule with check_retirement_readback in profile_retirement::owner_retirement_requires_a_single_match_or_existing_retired_row
    let retired = confirm_retirement_readback(true, 71u8);
    assert(retired is Ok);
    let result = confirm_retirement_readback(retired_profile_exists, not_found);
    assert((result is Ok) == retired_profile_exists);
    assert(!retired_profile_exists ==> result == Err(not_found));
}

pub fn check_profile_revision_lookup_key(profile_id: &str, revision: u32) {
    let largest = profile_revision_lookup_key("rev-a", u32::MAX);
    assert(largest.1 == 4_294_967_295); // checks profile_revision_lookup_key_rule with check_profile_revision_lookup_key in profile_lookup::direct_profile_lookup_keeps_id_fields_and_numeric_revision_type
    assert(largest.0@ == "rev-a"@);
    let zero = profile_revision_lookup_key("rev-b", 0);
    assert(zero.1 == 0 && zero.0@ == "rev-b"@);
    let lookup = profile_revision_lookup_key(profile_id, revision);
    assert(lookup.0@ == profile_id@ && lookup.1 as int == revision as int);
}

pub fn check_profile_publication_initial_guard(initial_only: bool) {
    let initial = profile_publication_initial_guard(true);
    assert(initial == Some(0)); // checks profile_publication_initial_guard_rule with check_profile_publication_initial_guard in profile_publication_write::publication_write_pins_initial_guard_and_after_image
    let ordinary = profile_publication_initial_guard(false);
    assert(ordinary is None);
    let result = profile_publication_initial_guard(initial_only);
    assert((result == Some(0)) == initial_only);
    assert(!initial_only ==> result is None);
}

pub fn check_profile_publication_miss(exists: bool, conflict: u8, not_found: u8) {
    let absent = profile_publication_miss(false, 7u8, 9u8);
    assert(absent == 9); // checks profile_publication_miss_rule with check_profile_publication_miss in profile_publication_write::publication_write_reads_existence_only_after_a_write_miss
    let found = profile_publication_miss(true, 7u8, 9u8);
    assert(found == 7);
    let result = profile_publication_miss(exists, conflict, not_found);
    assert(exists ==> result == conflict);
    assert(!exists ==> result == not_found);
}

pub fn check_profile_publication_revision(revision: u64) {
    let last = profile_publication_revision(4_294_967_295);
    assert(last == Some(u32::MAX)); // checks profile_publication_revision_rule with check_profile_publication_revision in profile_publication_write::publication_write_checks_schema_before_revision_and_preserves_refusals
    let overflow = profile_publication_revision(4_294_967_296);
    assert(overflow is None);
    let zero = profile_publication_revision(0);
    assert(zero == Some(0));
    let result = profile_publication_revision(revision);
    assert((result is Some) == (revision <= u32::MAX as u64));
    assert(result is Some ==> result->Some_0 as int == revision as int);
}

pub fn check_profile_listing_plan(owner: Option<&str>, public_only: bool, cursor: Option<&str>) {
    let public = profile_listing_plan(Some("owner-a"), true, Some("profile-a"));
    assert(public.public_visibility is Some && public.public_visibility->Some_0@ == "public"@); // checks profile_listing_plan_rule with check_profile_listing_plan in profile_page_reads::profile_pages_keep_visibility_owner_and_revision_cursor_query
    assert(public.owner is Some && public.owner->Some_0@ == "owner-a"@);
    assert(public.cursor is Some && public.cursor->Some_0@ == "profile-a"@);
    let ordinary = profile_listing_plan(None, false, None);
    assert(ordinary.public_visibility is None && ordinary.owner is None && ordinary.cursor is None);
    let result = profile_listing_plan(owner, public_only, cursor);
    assert(result.owner == owner && result.cursor == cursor);
    assert((result.public_visibility is Some) == public_only);
    assert(public_only ==> result.public_visibility->Some_0@ == "public"@);
}

pub fn check_revision_page_profile(profile_found: bool, missing: u8) {
    let absent = require_profile_for_revision_page(false, 9u8);
    assert(absent is Err && absent->Err_0 == 9); // checks revision_page_profile_rule with check_revision_page_profile in profile_page_reads::profile_pages_keep_visibility_owner_and_revision_cursor_query
    let present = require_profile_for_revision_page(true, 9u8);
    assert(present is Ok);
    let result = require_profile_for_revision_page(profile_found, missing);
    assert((result is Ok) == profile_found);
    assert(!profile_found ==> result->Err_0 == missing);
}

pub fn check_profile_page_trim(rows: Vec<u32>, limit: u16) {
    let mut page = Vec::new();
    page.push(11u32);
    page.push(22u32);
    let (retained, next) = trim_profile_page(page, 1);
    assert(next == Some(0) && retained@ == seq![11u32]); // checks profile_page_trim_rule with check_profile_page_trim in profile_page_reads::profile_page_rows_use_the_last_retained_key_and_decode_the_lookahead
    let mut exact = Vec::new();
    exact.push(33u32);
    let (retained, next) = trim_profile_page(exact, 1);
    assert(next is None && retained@ == seq![33u32]);
    let ghost previous = rows@;
    let (retained, next) = trim_profile_page(rows, limit);
    assert((next is Some) == (previous.len() > limit && previous.len() >= 2));
    assert(previous.len() > limit ==> retained@ == previous.drop_last());
    assert(previous.len() <= limit ==> retained@ == previous);
    assert(next is Some ==> next->Some_0 as int + 1 == retained@.len());
}

pub fn check_profile_retry_pause(attempt: usize, initial: bool) {
    let first = profile_retry_pause(0, true);
    assert(first is Immediate); // checks profile_retry_pause_rule with check_profile_retry_pause in profile_retry_pause::publication_retry_skips_first_attempt_and_yields_on_ordinary_retry
    let ordinary = profile_retry_pause(1, false);
    assert(ordinary is Yield);
    let start = profile_retry_pause(1, true);
    assert(start matches ProfileRetryPause::SleepMillis(10));
    let capped = profile_retry_pause(usize::MAX, true);
    assert(capped matches ProfileRetryPause::SleepMillis(160));

    let result = profile_retry_pause(attempt, initial);
    assert((result is Immediate) == (attempt == 0));
    assert((result is Yield) == (attempt > 0 && !initial));
    assert((result is SleepMillis) == (attempt > 0 && initial));
    if let ProfileRetryPause::SleepMillis(millis) = result {
        assert(10 <= millis <= 160);
        assert(attempt >= 5 ==> millis == 160);
    }
}

pub fn check_operator_retirable_profile(id: &str, default_id: &str, protected: u8) {
    proof {
        reveal_strlit("agp_default_v2");
        reveal_strlit("agp_user");
    }
    let default = operator_retirable_profile("agp_default_v2", "agp_default_v2", 7u8);
    assert(default is Err && default->Err_0 == 7); // checks operator_retirable_profile_rule with check_operator_retirable_profile in profile_operator_retirement::operator_retirement_protects_only_the_default_of_the_selected_kind
    let custom = operator_retirable_profile("agp_user", "agp_default_v2", 7u8);
    assert(custom is Ok);
    let result = operator_retirable_profile(id, default_id, protected);
    assert((result is Err) == (id@ == default_id@));
    assert(result is Err ==> result->Err_0 == protected);
}

pub fn check_operator_retirement_write(updated: Option<u8>) {
    let missing = operator_retirement_write(None::<u8>);
    assert(missing is ReadExisting); // checks operator_retirement_write_rule with check_operator_retirement_write in profile_operator_retirement::operator_retirement_requires_already_retired_evidence_after_a_miss
    let present = operator_retirement_write(Some(9u8));
    assert(present matches OperatorRetirementWrite::Updated(9));
    let result = operator_retirement_write(updated);
    assert((result is ReadExisting) == updated.is_none());
    if let OperatorRetirementWrite::Updated(row) = result {
        assert(updated == Some(row));
    }
}

pub fn check_operator_retirement_evidence(readback: bool, retired: bool, conflict: u8) {
    let active = operator_retirement_evidence(true, false, 5u8);
    assert(active is Err && active->Err_0 == 5); // checks operator_retirement_evidence_rule with check_operator_retirement_evidence in profile_operator_retirement::operator_retirement_requires_already_retired_evidence_after_a_miss
    let updated = operator_retirement_evidence(false, false, 5u8);
    assert(updated is Ok);
    let existing = operator_retirement_evidence(true, true, 5u8);
    assert(existing is Ok);
    let result = operator_retirement_evidence(readback, retired, conflict);
    assert((result is Ok) == (!readback || retired));
    assert(result is Err ==> result->Err_0 == conflict);
}

pub fn check_operator_profile_visibility(public: Option<bool>) {
    let private = operator_profile_visibility(Some(false));
    assert(private is Some && private->Some_0@ == "private"@); // checks operator_profile_visibility_rule with check_operator_profile_visibility in profile_operator_inventory::profile_inventory_filter_uses_exact_owner_visibility_and_cursor
    let visible = operator_profile_visibility(Some(true));
    assert(visible is Some && visible->Some_0@ == "public"@);
    let absent = operator_profile_visibility(None);
    assert(absent is None);
    let result = operator_profile_visibility(public);
    assert(result.is_some() == public.is_some());
    assert(public == Some(true) ==> result->Some_0@ == "public"@);
    assert(public == Some(false) ==> result->Some_0@ == "private"@);
}

pub fn check_operator_inventory_kind(filter: Option<&str>, kind: &str) {
    proof {
        reveal_strlit("agent");
        reveal_strlit("sandbox");
    }
    let excluded = operator_inventory_includes_kind(Some("sandbox"), "agent");
    assert(!excluded); // checks operator_inventory_kind_rule with check_operator_inventory_kind in profile_operator_inventory::operator_inventory_visits_the_selected_collections_in_order
    let included = operator_inventory_includes_kind(Some("sandbox"), "sandbox");
    assert(included);
    let unfiltered = operator_inventory_includes_kind(None, "agent");
    assert(unfiltered);
    let result = operator_inventory_includes_kind(filter, kind);
    assert(filter is None ==> result);
    if let Some(filter) = filter {
        assert(result == (filter@ == kind@));
    }
}

pub fn check_operator_inventory_window(count: usize, limit: u16) {
    let page = operator_inventory_window(5, 2);
    assert(page == (2, Some(1))); // checks operator_inventory_window_rule with check_operator_inventory_window in profile_operator_inventory::operator_inventory_keeps_stable_global_order_and_last_retained_cursor
    let exact = operator_inventory_window(2, 2);
    assert(exact == (2, None));
    let empty = operator_inventory_window(0, 2);
    assert(empty == (0, None));
    let result = operator_inventory_window(count, limit);
    assert(result.0 <= count && result.0 <= limit);
    assert(result.1.is_some() == (count > limit && limit > 0));
    assert(result.1 is Some ==> result.1->Some_0 as int + 1 == result.0);
}

pub fn check_profile_draft_write(expected: u64, proposed: u64, retired: bool) {
    let blocked = profile_draft_write_allowed(7, 8, true);
    assert(!blocked); // checks profile_draft_write_rule with check_profile_draft_write in profile_draft_mutation::profile_draft_mutation_requires_successor_and_preserves_field_refusal_order
    let next = profile_draft_write_allowed(7, 8, false);
    assert(next);
    let stale = profile_draft_write_allowed(7, 7, false);
    assert(!stale);
    let overflow = profile_draft_write_allowed(u64::MAX, 0, false);
    assert(!overflow);
    let allowed = profile_draft_write_allowed(expected, proposed, retired);
    assert(allowed == (!retired && proposed as int == expected as int + 1));
}

pub fn check_profile_draft_availability(kind: &str, warmup: bool) {
    proof {
        reveal_strlit("sandbox");
        reveal_strlit("workspace");
    }
    let workspace = profile_draft_availability("workspace", true);
    assert(workspace == (false, false)); // checks profile_draft_availability_rule with check_profile_draft_availability in profile_draft_mutation::only_sandbox_warmup_requires_an_existing_publication_and_availability_update
    let sandbox = profile_draft_availability("sandbox", true);
    assert(sandbox == (true, true));
    let idle = profile_draft_availability("sandbox", false);
    assert(idle == (true, false));
    let plan = profile_draft_availability(kind, warmup);
    assert(plan.0 == (kind@ == "sandbox"@));
    assert(plan.1 == (plan.0 && warmup));
}

pub fn check_retained_profile_kind(
    retained: Option<bool>, fenced: Option<bool>, dated: bool, kind: Option<&str>,
) {
    proof {
        reveal_strlit("agent");
        reveal_strlit("workspace");
        reveal_strlit("sandbox");
        reveal_strlit("Agent");
    }
    let undated = retained_profile_kind(Some(true), Some(true), false, Some("agent"));
    assert(undated is None); // checks retained_profile_kind_rule with check_retained_profile_kind in profile_retained_rules::retained_profile_kind_requires_both_fences_and_a_timestamp
    let agent = retained_profile_kind(Some(true), Some(true), true, Some("agent"));
    assert(agent == Some(RetainedProfileKind::Agent));
    let workspace = retained_profile_kind(Some(true), Some(true), true, Some("workspace"));
    assert(workspace == Some(RetainedProfileKind::Workspace));
    let sandbox = retained_profile_kind(Some(true), Some(true), true, Some("sandbox"));
    assert(sandbox == Some(RetainedProfileKind::Sandbox));
    let unknown = retained_profile_kind(Some(true), Some(true), true, Some("Agent"));
    assert(unknown is None);
    let missing = retained_profile_kind(None, Some(true), true, Some("agent"));
    assert(missing is None);
    let selected = retained_profile_kind(retained, fenced, dated, kind);
    assert(selected is Some ==> retained == Some(true) && fenced == Some(true) && dated);
    assert(selected == Some(RetainedProfileKind::Workspace)
        ==> kind is Some && kind->Some_0@ == "workspace"@);
}

pub fn check_retained_profile_field(row: Option<&str>, record: Option<&str>, canonical: &str) {
    proof {
        reveal_strlit("deleted-account");
        reveal_strlit("another-owner");
    }
    let different = retained_profile_field_matches(Some("deleted-account"), Some("another-owner"), "deleted-account");
    assert(!different); // checks retained_profile_field_rule with check_retained_profile_field in profile_retained_rules::retained_profile_rules_bind_mirrors_and_legacy_identities
    let matching = retained_profile_field_matches(Some("deleted-account"), Some("deleted-account"), "deleted-account");
    assert(matching);
    let missing = retained_profile_field_matches(Some("deleted-account"), None, "deleted-account");
    assert(!missing);
    let result = retained_profile_field_matches(row, record, canonical);
    assert(result ==> row is Some && record is Some);
    assert(result ==> row->Some_0@ == record->Some_0@ && record->Some_0@ == canonical@);
}

pub fn check_retained_profile_record(
    draft: bool, fork: bool, stamp: &str, mirror: Option<&str>, row_id: Option<&str>, record_id: Option<&str>,
) {
    proof {
        reveal_strlit("");
        reveal_strlit("retired");
        reveal_strlit("profile-a");
        reveal_strlit("profile-b");
    }
    let forked = retained_profile_record_allowed(false, true, "retired", Some("retired"), Some("profile-a"), Some("profile-a"));
    assert(!forked); // checks retained_profile_record_rule with check_retained_profile_record in profile_retained_rules::retained_profile_rules_bind_mirrors_and_legacy_identities
    let legacy = retained_profile_record_allowed(false, false, "retired", Some("retired"), None, Some(""));
    assert(legacy);
    let mismatched = retained_profile_record_allowed(false, false, "retired", Some("retired"), Some("profile-a"), Some("profile-b"));
    assert(!mismatched);
    let allowed = retained_profile_record_allowed(draft, fork, stamp, mirror, row_id, record_id);
    assert(allowed ==> !draft && !fork && mirror is Some && mirror->Some_0@ == stamp@);
    assert(allowed && row_id is Some && row_id->Some_0@ != ""@
        ==> record_id is Some && record_id->Some_0@ == row_id->Some_0@);
}

pub fn check_profile_revision_row(
    row_id: Option<&str>, row_revision: Option<i64>, id: &str, revision: u32,
    digest: &str, stored_digest: &str,
) {
    proof {
        reveal_strlit("agp_a");
        reveal_strlit("agp_b");
        reveal_strlit("content");
        reveal_strlit("stale");
    }
    let wrong_digest = profile_revision_row_matches(Some("agp_a"), Some(7), "agp_a", 7, "content", "stale");
    assert(!wrong_digest); // checks profile_revision_row_rule with check_profile_revision_row in profile_revision_reads::immutable_agent_revision_checks_exact_id_int64_and_digest
    let exact = profile_revision_row_matches(Some("agp_a"), Some(7), "agp_a", 7, "content", "content");
    assert(exact);
    let wrong_id = profile_revision_row_matches(Some("agp_b"), Some(7), "agp_a", 7, "content", "content");
    assert(!wrong_id);
    let missing_number = profile_revision_row_matches(Some("agp_a"), None, "agp_a", 7, "content", "content");
    assert(!missing_number);
    let accepted = profile_revision_row_matches(row_id, row_revision, id, revision, digest, stored_digest);
    assert(accepted ==> row_id is Some && row_id->Some_0@ == id@);
    assert(accepted ==> row_revision is Some && row_revision->Some_0 >= 0
        && row_revision->Some_0 as int == revision as int);
    assert(accepted ==> digest@ == stored_digest@);
}

pub fn check_profile_query_fields(
    fields: &[(Option<ProfileQueryValue<'_>>, ProfileQueryValue<'_>)], index: usize,
) {
    use ProfileQueryValue::{Int64, Null};

    let mismatch = [(Some(Int64(7)), Int64(8))];
    let different = profile_query_fields_match(&mismatch);
    proof {
        assert(mismatch@.len() == 1);
        assert(mismatch@[0] == (Some(Int64(7)), Int64(8)));
        assert(!profile_query_pair_matches(mismatch@[0]));
    }
    assert(!different); // checks profile_query_fields_rule with check_profile_query_fields in profile_aggregate_mirrors::profile_aggregate_mirrors_accept_exact_fields_for_all_three_profile_kinds

    let mirrors = [(Some(Int64(7)), Int64(7)), (Some(Null), Null)];
    let exact = profile_query_fields_match(&mirrors);
    proof {
        assert(mirrors@.len() == 2);
        assert forall|i: int| 0 <= i < mirrors@.len()
            implies #[trigger] profile_query_pair_matches(mirrors@[i]) by {
            assert(i == 0 || i == 1);
        }
    }
    assert(exact);

    let matches = profile_query_fields_match(fields);
    assert(fields@.len() == 0 ==> matches);
    assert(matches && index < fields.len() ==> fields@[index as int].0 is Some) by {
        if matches && index < fields.len() {
            assert(profile_query_pair_matches(fields@[index as int]));
        }
    }
}

pub fn check_profile_index_inventory() {
    let targets = profile_index_targets();
    assert(targets@[5].1 is Revision); // checks profile_index_inventory_rule with check_profile_index_inventory in profile_index_plan::startup_profile_indexes_cover_each_collection_in_order
    assert(targets@[5].0@ == "sandbox_profile_revisions"@);
    assert(targets@[0].0@ == "agent_profiles"@ && targets@[0].1 is Aggregate);
    assert(targets@[1].0@ == "agent_profile_revisions"@ && targets@[1].1 is Revision);
    assert(targets@[2].0@ == "workspace_profiles"@ && targets@[2].1 is Aggregate);
    assert(targets@[3].0@ == "workspace_profile_revisions"@ && targets@[3].1 is Revision);
    assert(targets@[4].0@ == "sandbox_profiles"@ && targets@[4].1 is Aggregate);
}

pub fn check_initial_profile_write(
    version: u64, forked: bool, write: InitialProfileWrite<'_>,
) {
    proof {
        reveal_strlit("private");
        reveal_strlit("public");
    }
    let public = require_initial_profile_write(
        1, false, InitialProfileWrite::Publish { retired: false, visibility: "public" }, 19u8,
    );
    assert(public == Err(19u8)); // checks initial_profile_write_rule with check_initial_profile_write in profile_initial_write::initial_profile_writes_refuse_invalid_draft_and_publication_state
    let private = require_initial_profile_write(
        1, false, InitialProfileWrite::Publish { retired: false, visibility: "private" }, 19u8,
    );
    assert(private == Ok(()));
    let retired = require_initial_profile_write(
        1, false, InitialProfileWrite::Publish { retired: true, visibility: "private" }, 19u8,
    );
    assert(retired == Err(19u8));
    let draft = require_initial_profile_write(1, false, InitialProfileWrite::CreateDraft, 19u8);
    assert(draft == Ok(()));
    let fork = require_initial_profile_write(1, true, InitialProfileWrite::CreateDraft, 19u8);
    assert(fork == Err(19u8));
    let stale = require_initial_profile_write(2, false, InitialProfileWrite::CreateDraft, 19u8);
    assert(stale == Err(19u8));

    let result = require_initial_profile_write(version, forked, write, 19u8);
    assert(result == Ok(()) ==> version == 1 && !forked);
    match write {
        InitialProfileWrite::CreateDraft => {
            assert(version == 1 && !forked ==> result == Ok(()));
        },
        InitialProfileWrite::Publish { retired, visibility } => {
            assert(result == Ok(()) ==> !retired && visibility@ == "private"@);
        },
    }
}

pub fn check_workspace_publication_name(name: String) {
    use cma_platform::rules::record_workspace_publication_name;
    let ghost expected = name@;
    let mut recorded = Vec::new();
    let accepted = record_workspace_publication_name(&mut recorded, name);
    assert(accepted && recorded@.len() == 1 && recorded@[0]@ == expected); // checks workspace_publication_name_rule with check_workspace_publication_name in workspace_publication_names_are_exact_and_keep_order

    let mut literal = Vec::new();
    proof {
        reveal_strlit("workspace-a");
        reveal_strlit("workspace-b");
    }
    let retained = record_workspace_publication_name(&mut literal, "workspace-a".to_string());
    let distinct = record_workspace_publication_name(&mut literal, "workspace-b".to_string());
    let repeated = record_workspace_publication_name(&mut literal, "workspace-a".to_string());
    assert(retained && distinct && !repeated);
    assert(literal@.len() == 2 && literal@[0]@ == "workspace-a"@ && literal@[1]@ == "workspace-b"@);
}

pub fn check_profile_pin_digest(expected: &str, observed: &str) {
    use cma_platform::rules::profile_pin_digest_matches;
    let checked = profile_pin_digest_matches(Some(expected), observed);
    assert(checked == (expected@ == observed@)); // checks profile_pin_digest_rule with check_profile_pin_digest in profile_pin_digest_requires_exact_supplied_evidence
    let unspecified = profile_pin_digest_matches(None, observed);
    assert(unspecified);
    proof { reveal_strlit("one"); reveal_strlit("two"); }
    let refused = profile_pin_digest_matches(Some("one"), "two");
    assert(!refused);
}

pub fn check_retained_availability(owner: &str, created_at: &str, profile: &str, observed: &str) {
    use cma_platform::rules::retained_availability_action;
    let same = (owner, created_at, profile);
    let row = (Some(owner), Some(created_at), Some(observed));
    let result = retained_availability_action(same, row, Some(false));
    assert((result is Fence) == (profile@ == observed@)); // checks retained_availability_rule with check_retained_availability in retained_availability_fences_only_the_original_sandbox
    let correct = (Some(owner), Some(created_at), Some(profile));
    let keep = retained_availability_action(same, correct, Some(true));
    assert(keep is KeepAlive);
    let absent = retained_availability_action(("owner", "created", "profile"), (Some("owner"), None, Some("profile")), Some(true));
    assert(absent is Corrupt);
}

pub fn check_switch_activity_followup(duplicate_error: Option<bool>) {
    let result = switch_activity_followup(duplicate_error);
    assert((result is Confirm) == (duplicate_error == Some(true))); // checks switch_activity_followup_rule with check_switch_activity_followup in switch_activity_reads_back_only_duplicate_insertions
    let confirmed = switch_activity_followup(None);
    assert(confirmed is Complete);
    let refused = switch_activity_followup(Some(false));
    assert(refused is Refuse);
}

pub fn check_owned_initial_agent(expected: &str, observed: &str) {
    proof { reveal_strlit("private"); reveal_strlit("public"); reveal_strlit("owner"); }
    let check = owned_initial_agent_allowed(expected, observed, true, "private", false);
    assert(check == (expected@ == observed@)); // checks owned_initial_agent_rule with check_owned_initial_agent in owned_initial_agent_requires_private_current_exact_owner
    let accepted = owned_initial_agent_allowed("owner", "owner", true, "private", false);
    assert(accepted);
    let refused = owned_initial_agent_allowed("owner", "owner", true, "public", false);
    assert(!refused);
}

pub fn check_agent_profile_content_match(expected: &str, observed: &str) {
    let first = AgentProfileContentView {
        isolated: false, model: None, effort: 1, permission: 0, skills: &[], prompt: expected,
    };
    let second = AgentProfileContentView {
        isolated: false, model: None, effort: 1, permission: 0, skills: &[], prompt: observed,
    };
    let checked = agent_profile_content_matches(first, second);
    assert(checked == (expected@ == observed@)); // checks agent_profile_content_match_rule with check_agent_profile_content_match in owned_initial_agent_content_keeps_skill_order_and_every_field
    proof { reveal_strlit("task"); reveal_strlit("different"); }
    let offered = AgentProfileContentView {
        isolated: false, model: None, effort: 1, permission: 0, skills: &[], prompt: "task",
    };
    let unchanged = AgentProfileContentView {
        isolated: false, model: None, effort: 1, permission: 0, skills: &[], prompt: "task",
    };
    let changed = AgentProfileContentView {
        isolated: false, model: None, effort: 1, permission: 0, skills: &[], prompt: "different",
    };
    let accepted = agent_profile_content_matches(offered, unchanged);
    assert(accepted);
    let refused = agent_profile_content_matches(unchanged, changed);
    assert(!refused);
}

pub fn check_pinned_agent_roster_step(completed: usize, declared: usize, resolved: usize) {
    let step = pinned_agent_roster_step(completed, declared, resolved);
    assert((step is Complete) == (completed == resolved && completed == declared)); // checks pinned_agent_roster_step_rule with check_pinned_agent_roster_step in pinned_agent_roster_uses_original_slots_and_stops_at_the_first_refusal
    if let PinnedAgentRosterStep::Build(index) = step {
        assert(index as usize == completed);
    }
    let last = pinned_agent_roster_step(65_535, 65_536, 65_536);
    assert(matches!(last, PinnedAgentRosterStep::Build(65_535)));
    let missing = pinned_agent_roster_step(1, 2, 1);
    assert(missing is Refuse);
}

pub fn check_draft_pin_admission_gate(refusal: u8) {
    let denied = draft_pin_admission_gate(Ok::<bool, u8>(false));
    assert(denied == Err(None)); // checks draft_pin_admission_gate_rule with check_draft_pin_admission_gate in draft_admission_preserves_the_first_refusal_and_terminal_order
    let unreachable = draft_pin_admission_gate(Err(refusal));
    assert(unreachable == Err(Some(refusal)));
    let ready = draft_pin_admission_gate(Ok::<bool, u8>(true));
    assert(ready == Ok(()));
}

pub fn check_draft_transaction_conflict(unknown: bool, code: Option<i32>) {
    let result = draft_transaction_conflict(unknown, code);
    assert(result == (unknown || code == Some(112))); // checks draft_transaction_conflict_rule with check_draft_transaction_conflict in draft_transaction_conflicts_keep_exact_commit_label_and_command_code
    let refused = draft_transaction_conflict(false, Some(11000));
    assert(!refused);
    let conflict = draft_transaction_conflict(false, Some(112));
    assert(conflict);
}

pub fn check_draft_pin_read(required: bool, exact: Option<bool>) {
    let fenced = draft_pin_read(Some(Some(true)), required, exact);
    assert(fenced is Refuse); // checks draft_pin_read_rule with check_draft_pin_read in draft_pin_reads_keep_fences_and_unresolved_placeholders_distinct
    let earlier_required = draft_pin_read(None, true, None);
    assert(earlier_required is Validate);
    let probe = draft_pin_read(Some(Some(false)), false, None);
    assert(probe is ReadRevision);
    let missing = draft_pin_read(Some(Some(false)), false, Some(false));
    assert(missing is Unresolved);
}

pub fn check_settings_write_followup(evidence: Result<Option<u64>, Option<(bool,u8)>>) {
    let result = settings_write_followup(evidence);
    let ghost conflict = evidence == Ok(None)
        || (evidence is Err && evidence->Err_0 is Some && evidence->Err_0->Some_0.0);
    assert((result is ReadConflict) == conflict); // checks settings_write_followup_rule with check_settings_write_followup in settings_write_distinguishes_readback_and_unavailable_references
    let stored = settings_write_followup::<u64,u8>(Ok(Some(3)));
    assert(matches!(stored, SettingsWriteFollowup::Decode(3)));
    let fenced = settings_write_followup::<u64,u8>(Err(None));
    assert(fenced is ReferenceUnavailable);
    let unavailable = settings_write_followup::<u64,u8>(Err(Some((false, 9))));
    assert(matches!(unavailable, SettingsWriteFollowup::Unavailable(9)));
}

pub fn check_marketplace_fork_guard_collections() {
    use cma_platform::profiles::MarketplaceKind::*;
    proof {
        reveal_strlit("agent_profiles");
        reveal_strlit("agent_profile_revisions");
        reveal_strlit("workspace_profiles");
        reveal_strlit("workspace_profile_revisions");
        reveal_strlit("sandbox_profiles");
        reveal_strlit("sandbox_profile_revisions");
    }
    let agent = marketplace_fork_guard_collections(Agent);
    assert(agent.0@ == "agent_profiles"@ && agent.1@ == "agent_profile_revisions"@); // checks marketplace_fork_guard_rule with check_marketplace_fork_guard_collections in marketplace_fork_binds_each_aggregate_before_its_revision
    let workspace = marketplace_fork_guard_collections(Workspace);
    assert(workspace.0@ == "workspace_profiles"@ && workspace.1@ == "workspace_profile_revisions"@);
    let sandbox = marketplace_fork_guard_collections(Sandbox);
    assert(sandbox.0@ == "sandbox_profiles"@ && sandbox.1@ == "sandbox_profile_revisions"@);
}

pub fn check_inactivity_fence_action(revision: u64, missing: u8, refusal: u8) {
    let accepted = inactivity_fence_action(Some((revision, None)), missing);
    assert(accepted == InactivityFenceAction::Fence(revision)); // checks inactivity_fence_rule with check_inactivity_fence_action in inactivity_fences_only_the_observed_accepted_revision
    let refused = inactivity_fence_action(Some((revision, Some(refusal))), missing);
    assert(refused == InactivityFenceAction::Refuse(refusal));
    let absent = inactivity_fence_action(None, missing);
    assert(absent == InactivityFenceAction::Refuse(missing));
    let latest = inactivity_fence_action(Some((u64::MAX, None)), 9);
    assert(latest == InactivityFenceAction::Fence(u64::MAX));
}

pub fn check_binding_keeps_alive(observed: Option<bool>) {
    let from_binding = binding_keeps_alive(observed);
    assert(from_binding ==> observed == Some(true)); // checks binding_keeps_alive_rule with check_binding_keeps_alive in legacy_binding_keeps_alive_only_on_positive_evidence
    assert(observed == Some(true) ==> from_binding);
    let yes = binding_keeps_alive(Some(true));
    let no = binding_keeps_alive(Some(false));
    let unknown = binding_keeps_alive(None);
    assert(yes && !no && !unknown);
}

pub fn check_catalogue_keep_alive(stored: Option<bool>) {
    let action = catalogue_keep_alive(stored);
    assert((action is Fence) == (stored == Some(false))); // checks catalogue_keep_alive_rule with check_catalogue_keep_alive in catalogue_keep_alive_distinguishes_missing_explicit_and_fenced_policy
    assert((action is KeepAlive) == (stored == Some(true)));
    assert((action is ReadRetained) == (stored is None));
    let absent = catalogue_keep_alive(None);
    let approved = catalogue_keep_alive(Some(true));
    let inactive = catalogue_keep_alive(Some(false));
    assert(absent is ReadRetained && approved is KeepAlive && inactive is Fence);
}

pub fn check_authoring_description(content: &[u8], witness: usize)
    requires witness < content.len()
{
    let present = valid_authoring_description(Some(content));
    assert(content@[witness as int] == 0 ==> !present); // checks authoring_description_rule with check_authoring_description in authoring_description_admission_uses_utf8_bytes_and_refuses_nul
    assert(content.len() > 6_144 ==> !present);
    let absent = valid_authoring_description(None);
    assert(absent);
    let empty: &[u8] = &[];
    let nul: &[u8] = &[0u8];
    assert(empty@.len() == 0);
    assert(nul@.len() == 1 && nul@[0] == 0);
    let accepted = valid_authoring_description(Some(empty));
    let rejected = valid_authoring_description(Some(nul));
    assert(accepted);
    assert(!rejected);
}

pub fn check_binding_profile_key(digest: &str) {
    proof {
        reveal_strlit("agp_");
        reveal_strlit("wkp_");
        reveal_strlit("sbp_");
        reveal_strlit("fixture");
    }
    let agent = binding_profile_key(RetainedProfileKind::Agent, digest);
    assert(agent.0@ == "agp_"@ + digest@ && agent.1 == 1); // checks binding_profile_key_rule with check_binding_profile_key in bound_profile_revisions_keep_the_exact_identity_and_missing_refusal
    let workspace = binding_profile_key(RetainedProfileKind::Workspace, digest);
    assert(workspace.0@ == "wkp_"@ + digest@ && workspace.1 == 1);
    let sandbox = binding_profile_key(RetainedProfileKind::Sandbox, "fixture");
    assert(sandbox.0@ == "sbp_"@ + "fixture"@ && sandbox.1 == 1);
}

pub fn check_required_bound_profile(content: u64, missing: u8) {
    let retained = require_bound_profile(Some(content), missing);
    assert(retained == Ok(content)); // checks required_bound_profile with check_required_bound_profile in bound_profile_revisions_keep_the_exact_identity_and_missing_refusal
    let absent = require_bound_profile::<u64, _>(None, missing);
    assert(absent == Err(missing));
    let exact = require_bound_profile(Some(21u64), 9u8);
    assert(exact == Ok(21));
}

pub fn check_bot_profile_pins(
    sandbox: (&str, u32, &str), workspace: (&str, u32, &str), agent: (&str, u32, &str),
) {
    let reads = bot_profile_pins(sandbox, workspace, agent);
    assert(reads@[0] == BotProfilePin::Sandbox(sandbox)); // checks bot_profile_pin_order with check_bot_profile_pins in bot_pin_plan_keeps_the_exact_read_order_and_coordinates
    assert(reads@[1] == BotProfilePin::Workspace(workspace));
    assert(reads@[2] == BotProfilePin::Agent(agent));
    let literal = bot_profile_pins(("s", 1, "sd"), ("w", 2, "wd"), ("a", 3, "ad"));
    assert(literal@[1] == BotProfilePin::Workspace(("w", 2, "wd")));
}

pub fn check_budget_timezone_name(name: &[u8]) {
    let accepted = budget_timezone_name_allowed(name);
    assert(name.len() > 128 ==> !accepted); // checks budget_timezone_name_rule with check_budget_timezone_name in accounting_calendar_respects_local_midnight_and_epoch
    assert(name.len() <= 128 ==> accepted);
    let at_limit: &[u8] = &[b'A'; 128];
    let over_limit: &[u8] = &[b'A'; 129];
    let last = budget_timezone_name_allowed(at_limit);
    let excess = budget_timezone_name_allowed(over_limit);
    assert(last && !excess);
}

pub fn check_budget_day_offset(day: i32, epoch: i32) {
    let result = budget_day_offset(day, epoch);
    assert(day < epoch ==> result is None); // checks budget_day_offset_rule with check_budget_day_offset in accounting_calendar_respects_local_midnight_and_epoch
    assert(day >= epoch ==> result is Some && result->Some_0 as int == day as int - epoch as int);
    let at_epoch = budget_day_offset(2_440_588, 2_440_588);
    let after = budget_day_offset(2_440_589, 2_440_588);
    let before = budget_day_offset(2_440_587, 2_440_588);
    assert(at_epoch == Some(0) && after == Some(1) && before is None);
}

pub fn check_budget_reset_plan(gap: bool, earlier: i64) {
    let action = budget_reset_plan(gap, earlier);
    assert(gap ==> action == BudgetResetAction::ReadTransition(earlier)); // checks budget_reset_plan_rule with check_budget_reset_plan in accounting_calendar_respects_local_midnight_and_epoch
    assert(!gap ==> action == BudgetResetAction::At(earlier));
    let exact = budget_reset_plan(false, -1i64);
    let missing = budget_reset_plan(true, 123i64);
    assert(exact == BudgetResetAction::At(-1i64) && missing == BudgetResetAction::ReadTransition(123i64));
}

pub fn check_configured_owner(owners: &[&str], owner: &str) {
    if !owners.is_empty() && owners[0] == owner {
        let first = configured_owner_index(owners, owner);
        assert(first == Some(0)); // checks configured_owner_rule with check_configured_owner in budget_owner_override_precedes_the_enabled_default
    }
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
    }
    let examples: &[&str] = &["a", "b", "b"];
    let found = configured_owner_index(examples, "b");
    let missing = configured_owner_index(&[], "b");
    assert(found == Some(1) && missing is None);
}

pub fn check_budget_policy_entry(kind: BudgetPolicyEntry, prior: &[&str], id: &str) {
    let observed = budget_policy_entry_allowed(kind, prior, id);
    if !prior.is_empty() && prior[0] == id {
        assert(!observed); // checks budget_policy_entry_rule with check_budget_policy_entry in budget_settings_preserve_completeness_uniqueness_and_limits
    }
    proof {
        reveal_strlit("");
        assert(""@.len() == 0);
    }
    let empty: &[&str] = &[];
    assert(empty@.len() == 0);
    let nameless_owner = budget_policy_entry_allowed(BudgetPolicyEntry::Owner, empty, "");
    let first_model = budget_policy_entry_allowed(BudgetPolicyEntry::Model, empty, "model-a");
    assert(!nameless_owner && first_model);
}

pub fn check_admitted_budget_quote(first: cma_platform::budget::BudgetError) {
    use cma_platform::budget::BudgetError;
    let refused = admitted_budget_quote(Err(first), Some(Err(BudgetError::OwnerExhausted)));
    assert(refused == Err(first)); // checks admitted_budget_quote_rule with check_admitted_budget_quote in budget_quote_binds_model_fingerprint_and_token_units
    let accepted = admitted_budget_quote(Ok(()), Some(Ok(())));
    let absent = admitted_budget_quote(Ok(()), None);
    assert(accepted == Ok(()) && absent == Err(BudgetError::InvalidPolicy));
}

pub fn check_budget_error_wire_fields() {
    use cma_platform::budget::BudgetError::*;
    proof {
        reveal_strlit("owner_exhausted");
        reveal_strlit("turn_exhausted");
        reveal_strlit("unavailable");
        reveal_strlit("invalid_policy");
        reveal_strlit("platform_exhausted");
    }
    let owner = budget_error_wire_fields(OwnerExhausted);
    assert(owner.0 == 0 && owner.1@ == "owner_exhausted"@); // checks budget_error_wire_fields_rule with check_budget_error_wire_fields in budget_error_serialization_preserves_the_five_distinct_tags
    let turn = budget_error_wire_fields(TurnExhausted);
    let unavailable = budget_error_wire_fields(Unavailable);
    let invalid = budget_error_wire_fields(InvalidPolicy);
    let platform = budget_error_wire_fields(PlatformExhausted);
    assert(turn.0 == 1 && turn.1@ == "turn_exhausted"@);
    assert(unavailable.0 == 2 && unavailable.1@ == "unavailable"@);
    assert(invalid.0 == 3 && invalid.1@ == "invalid_policy"@);
    assert(platform.0 == 4 && platform.1@ == "platform_exhausted"@);
}

pub fn check_budget_error_from_wire_index(index: u32) {
    use cma_platform::budget::BudgetError::*;
    let absent = budget_error_from_wire_index(index);
    assert(index > 4 ==> absent is None); // checks budget_error_from_wire_index_rule with check_budget_error_from_wire_index in budget_error_serialization_preserves_the_five_distinct_tags
    let owner = budget_error_from_wire_index(0);
    let turn = budget_error_from_wire_index(1);
    let unavailable = budget_error_from_wire_index(2);
    let invalid = budget_error_from_wire_index(3);
    let platform = budget_error_from_wire_index(4);
    let outside = budget_error_from_wire_index(5);
    assert(owner == Some(OwnerExhausted) && turn == Some(TurnExhausted));
    assert(unavailable == Some(Unavailable) && invalid == Some(InvalidPolicy));
    assert(platform == Some(PlatformExhausted) && outside is None);
}

pub fn check_marketplace_publication_scan(expected: u32) {
    let allowed = marketplace_publication_scan_allowed(expected);
    assert(expected == 0 ==> !allowed); // checks marketplace_publication_scan_rule with check_marketplace_publication_scan in operator::marketplace_publication_requires_contiguous_revisions
    let first = marketplace_publication_scan_allowed(1);
    assert(first);
}

pub fn check_marketplace_revision_step(seen: u32, observed: u32) {
    let step = marketplace_revision_step(seen, observed);
    assert(seen == u32::MAX ==> step == Err(MarketplaceRevisionRefusal::Overflow)); // checks marketplace_revision_step_rule with check_marketplace_revision_step in operator::marketplace_publication_requires_contiguous_revisions
    let first = marketplace_revision_step(0, 1);
    let gap = marketplace_revision_step(1, 3);
    assert(first == Ok(1));
    assert(gap == Err(MarketplaceRevisionRefusal::Discontinuity));
}

pub fn check_marketplace_publication_matches(
    expected: u32, seen: u32, expected_at: Option<&str>, latest_at: Option<&str>,
) {
    let matches = marketplace_publication_matches(expected, seen, expected_at, latest_at);
    assert(expected != seen ==> !matches); // checks marketplace_publication_matches_rule with check_marketplace_publication_matches in operator::marketplace_publication_requires_contiguous_revisions
    let exact = marketplace_publication_matches(1, 1, Some("t"), Some("t"));
    let missing = marketplace_publication_matches(1, 1, Some("t"), None);
    assert(exact && !missing);
}

pub fn check_marketplace_visibility_plan(
    internal: bool, kind: cma_platform::profiles::MarketplaceKind, visibility: &str,
) {
    use cma_platform::profiles::MarketplaceKind;
    proof { reveal_strlit("public"); reveal_strlit("private"); }
    let action = marketplace_visibility_plan(internal, kind, visibility);
    assert(!internal && visibility@ == "public"@ ==> action is ScanBeforeWrite); // checks marketplace_visibility_plan_rule with check_marketplace_visibility_plan in operator::marketplace_visibility_requires_scan_and_disables_private_sandbox_warmup
    let internal = marketplace_visibility_plan(true, MarketplaceKind::Agent, "public");
    let public = marketplace_visibility_plan(false, MarketplaceKind::Sandbox, "public");
    let private_sandbox = marketplace_visibility_plan(false, MarketplaceKind::Sandbox, "private");
    let private_agent = marketplace_visibility_plan(false, MarketplaceKind::Agent, "private");
    assert(internal is Refuse && public is ScanBeforeWrite);
    assert(private_sandbox is WriteWithWarmupDisabled && private_agent is Write);
}

pub fn check_marketplace_public_row() {
    proof { reveal_strlit("public"); reveal_strlit("private"); }
    let internal = marketplace_public_row_visible(true, "public", false);
    assert(!internal); // checks marketplace_public_row_rule with check_marketplace_public_row in operator::marketplace_publication_controls_the_public_row_and_author
    let retired = marketplace_public_row_visible(false, "public", true);
    let private = marketplace_public_row_visible(false, "private", false);
    let public = marketplace_public_row_visible(false, "public", false);
    assert(!retired && !private && public);
}

pub fn check_marketplace_publication_metadata() {
    let pending = marketplace_publication_metadata_matches(0, Some("t"));
    assert(!pending); // checks marketplace_publication_metadata_rule with check_marketplace_publication_metadata in operator::marketplace_publication_controls_the_public_row_and_author
    let unpublished = marketplace_publication_metadata_matches(0, None);
    let missing = marketplace_publication_metadata_matches(1, None);
    let published = marketplace_publication_metadata_matches(1, Some("t"));
    assert(unpublished && !missing && published);
}

pub fn check_marketplace_publication_timestamp() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
    }
    let changed = marketplace_publication_timestamp_matches(Some("a"), "b");
    assert(!changed); // checks marketplace_publication_timestamp_rule with check_marketplace_publication_timestamp in operator::marketplace_publication_controls_the_public_row_and_author
    let matching = marketplace_publication_timestamp_matches(Some("a"), "a");
    let missing = marketplace_publication_timestamp_matches(None, "a");
    assert(matching && !missing);
}

pub fn check_marketplace_author_display(label: &str) {
    proof {
        reveal_strlit("system");
        reveal_strlit("owner");
        reveal_strlit("CMA");
        reveal_strlit("Author unavailable");
    }
    let listed = marketplace_author_display(Some(label), "system", "system");
    assert(listed@ == label@); // checks marketplace_author_display_rule with check_marketplace_author_display in operator::marketplace_publication_controls_the_public_row_and_author
    let builtin = marketplace_author_display(None, "system", "system");
    let absent = marketplace_author_display(None, "owner", "system");
    assert(builtin@ == "CMA"@ && absent@ == "Author unavailable"@);
}

pub fn check_marketplace_public_lookup(id: &str) {
    proof { reveal_strlit("public"); reveal_strlit("agp_a"); }
    let filter = marketplace_public_lookup_values(id);
    assert(filter.2); // checks marketplace_public_lookup_rule with check_marketplace_public_lookup in operator::marketplace_filters_keep_profile_and_owner_addresses
    assert(filter.0@ == id@ && filter.1@ == "public"@);
    let literal = marketplace_public_lookup_values("agp_a");
    assert(literal.0@ == "agp_a"@ && literal.1@ == "public"@ && literal.2);
}

pub fn check_marketplace_owned_lookup(id: &str, owner: &str) {
    proof { reveal_strlit("agp_a"); reveal_strlit("owner"); }
    let filter = marketplace_owned_lookup_values(id, owner);
    assert(filter.1@ == owner@); // checks marketplace_owned_lookup_rule with check_marketplace_owned_lookup in operator::marketplace_filters_keep_profile_and_owner_addresses
    assert(filter.0@ == id@);
    let literal = marketplace_owned_lookup_values("agp_a", "owner");
    assert(literal.0@ == "agp_a"@ && literal.1@ == "owner"@);
}

pub fn check_marketplace_fork_dispatch() {
    use cma_platform::profiles::MarketplaceKind::{Agent, Sandbox, Workspace};
    let mismatch = marketplace_fork_dispatch(Agent, Workspace);
    assert(mismatch is None); // checks marketplace_fork_dispatch_rule with check_marketplace_fork_dispatch in marketplace_fork_guards_preserve_storage_coordinates_and_visibility
    let sandbox = marketplace_fork_dispatch(Sandbox, Sandbox);
    assert(sandbox == Some(Sandbox));
}

pub fn check_marketplace_fork_guard_values(id: &str, revision: u32, schema: i64) {
    let values = marketplace_fork_guard_values(id, revision, schema);
    assert(values.erasure_fenced); // checks marketplace_fork_guard_values_rule with check_marketplace_fork_guard_values in marketplace_fork_guards_preserve_storage_coordinates_and_visibility
    assert(values.id@ == id@ && values.revision as int == revision as int && values.schema == schema);
    let literal = marketplace_fork_guard_values("wkp_copy", 7, 17);
    assert(literal.revision == 7 && literal.schema == 17 && literal.internal);
}

pub fn check_marketplace_fork_initial_values<I, O, D>(
    id: I, owner: O, source_id: I, revision: u32, description: String, draft: D,
) {
    use cma_platform::profiles::ProfileVisibility;
    let values = marketplace_fork_initial_values(id, owner, source_id, revision, description, draft);
    assert(values.visibility == ProfileVisibility::Private); // checks marketplace_fork_initial_values_rule with check_marketplace_fork_initial_values in marketplace_fork_initial_values_preserve_typed_provenance
    assert(values.id == id && values.owner == owner && values.draft == draft);
    assert(values.description@ == description@);
    assert(values.forked_from == Some((source_id, revision)));
    assert(values.uses_count == 0 && values.draft_version == 1 && !values.internal && values.retired_at is None);
    let example = marketplace_fork_initial_values(4u32, 2u32, 3u32, 12, String::new(), 10u32);
    assert(example.id == 4 && example.owner == 2 && example.draft == 10);
    assert(example.forked_from == Some((3, 12)));
    assert(example.visibility != ProfileVisibility::Public);
}

pub fn check_marketplace_locator_kind(locator: &cma_platform::profiles::MarketplaceLocator) {
    use cma_platform::profiles::{MarketplaceKind, MarketplaceLocator};
    let kind = locator.kind();
    match locator {
        MarketplaceLocator::Agent(_) => {
            assert(kind == MarketplaceKind::Agent); // checks marketplace_locator_kind_rule with check_marketplace_locator_kind in marketplace_locator_keeps_the_exact_typed_address
        }
        MarketplaceLocator::Workspace(_) => assert(kind == MarketplaceKind::Workspace),
        MarketplaceLocator::Sandbox(_) => assert(kind == MarketplaceKind::Sandbox),
    }
}

pub fn check_marketplace_locator_id(locator: &cma_platform::profiles::MarketplaceLocator) {
    use cma_platform::profiles::MarketplaceLocator;
    let id = locator.as_str();
    match locator {
        MarketplaceLocator::Agent(profile_id) => {
            assert(id@ == profile_id.0@); // checks marketplace_locator_id_rule with check_marketplace_locator_id in marketplace_locator_keeps_the_exact_typed_address
        }
        MarketplaceLocator::Workspace(profile_id) => assert(id@ == profile_id.0@),
        MarketplaceLocator::Sandbox(profile_id) => assert(id@ == profile_id.0@),
    }
}

pub fn check_marketplace_collection_pair<T>(agent: [T; 2], workspace: [T; 2], sandbox: [T; 2]) {
    use cma_platform::profiles::MarketplaceKind::{Agent, Sandbox, Workspace};
    let pair = marketplace_collection_pair(Agent, agent, workspace, sandbox);
    assert(pair@ == agent@); // checks marketplace_collection_pair_rule with check_marketplace_collection_pair in marketplace_collection_pair_keeps_aggregate_before_revision
    let workspace_pair = marketplace_collection_pair(Workspace, [10u32, 11], [20, 21], [30, 31]);
    assert(workspace_pair@[0] == 20 && workspace_pair@[1] == 21);
    assert(workspace_pair@[0] != 30);
    let sandbox_pair = marketplace_collection_pair(Sandbox, [10u32, 11], [20, 21], [30, 31]);
    assert(sandbox_pair@[0] == 30 && sandbox_pair@[1] == 31);
}

pub fn check_marketplace_fork_ordered_guards<D>(
    kind: cma_platform::profiles::MarketplaceKind, aggregate: D, revision: D,
) {
    use cma_platform::profiles::MarketplaceKind::{Agent, Sandbox};
    let guards = marketplace_fork_ordered_guards(kind, aggregate, revision);
    assert(guards@[0].1 == aggregate); // checks marketplace_fork_ordered_guards_rule with check_marketplace_fork_ordered_guards in marketplace_fork_guard_order_preserves_exact_documents
    assert(guards@[1].1 == revision);
    proof! {
        reveal_strlit("agent_profiles");
        reveal_strlit("agent_profile_revisions");
        reveal_strlit("sandbox_profiles");
        reveal_strlit("sandbox_profile_revisions");
    }
    let agents = marketplace_fork_ordered_guards(Agent, 101u32, 303);
    assert(agents@[0].0@ == "agent_profiles"@ && agents@[0].1 == 101);
    assert(agents@[1].0@ == "agent_profile_revisions"@ && agents@[1].1 == 303);
    assert(agents@[0].0@ != agents@[1].0@ && agents@[0].1 != agents@[1].1);
    let sandboxes = marketplace_fork_ordered_guards(Sandbox, 808u32, 102);
    assert(sandboxes@[0].0@ == "sandbox_profiles"@ && sandboxes@[1].0@ == "sandbox_profile_revisions"@);
}

pub fn check_marketplace_revision_address(address: MarketplaceRevisionAddress) {
    proof { reveal_strlit("later"); }
    use cma_platform::profiles::MarketplaceKind;
    let result = marketplace_revision_address(address);
    match address {
        MarketplaceRevisionAddress::Agent(id, revision, published_at) => {
            assert(result.0 == MarketplaceKind::Agent); // checks marketplace_revision_address_rule with check_marketplace_revision_address in marketplace_revision_address_preserves_typed_provenance
            assert(result.1@ == id.0@ && result.2 == revision && result.3@ == published_at@);
        }
        MarketplaceRevisionAddress::Workspace(id, revision, published_at) => {
            assert(result.0 == MarketplaceKind::Workspace && result.1@ == id.0@ && result.2 == revision && result.3@ == published_at@);
            let literal = marketplace_revision_address(MarketplaceRevisionAddress::Workspace(id, 17, "later"));
            assert(literal.0 == MarketplaceKind::Workspace && literal.0 != MarketplaceKind::Sandbox);
            assert(literal.1@ == id.0@ && literal.2 == 17 && literal.3@ == "later"@);
        }
        MarketplaceRevisionAddress::Sandbox(id, revision, published_at) => {
            assert(result.0 == MarketplaceKind::Sandbox && result.1@ == id.0@ && result.2 == revision && result.3@ == published_at@);
        }
    }

}

pub fn check_marketplace_use_counter_plan(id: &str, schema: i64) {
    proof {
        reveal_strlit("uses_count");
        reveal_strlit("record.uses_count");
        reveal_strlit("$uses_count");
        reveal_strlit("$record.uses_count");
        reveal_strlit("long");
        reveal_strlit("agp_fixture");
    }
    let plan = marketplace_use_counter_plan(id, schema);
    assert(plan.increment == 1); // checks marketplace_use_counter_plan_rule with check_marketplace_use_counter_plan in marketplace_use_counter_write_keeps_the_exact_mirror_and_limit
    assert(plan.id@ == id@ && plan.schema == schema);
    assert(plan.initial == 0 && plan.limit == i64::MAX && plan.increment != 2);
    assert(plan.count_field@ == "uses_count"@ && plan.mirror_field@ == "record.uses_count"@);
    assert(plan.count_expression@ == "$uses_count"@ && plan.mirror_expression@ == "$record.uses_count"@);
    let literal = marketplace_use_counter_plan("agp_fixture", 19);
    assert(literal.id@ == "agp_fixture"@ && literal.schema == 19 && literal.storage_type@ == "long"@);
}

pub fn check_activity_reservation_write(rows: &[u32]) {
    let operation = activity_reservation_write(rows);
    assert(rows@.len() == 1 ==> operation is Append); // checks activity_reservation_write_rule with check_activity_reservation_write in activity_reservation_write_uses_the_original_batch
    assert(rows@.len() == 0 ==> operation is Empty);
    assert(rows@.len() > 1 ==> match operation {
        ActivityReservationWrite::Reserve(batch) => batch@ == rows@,
        _ => false,
    });
    let single = activity_reservation_write(&[17u32]);
    assert(match single {
        ActivityReservationWrite::Append(record) => *record == 17,
        _ => false,
    });
    let multiple = activity_reservation_write(&[23u32, 15]);
    assert(match multiple {
        ActivityReservationWrite::Reserve(batch) => batch@[0] == 23 && batch@[1] == 15,
        _ => false,
    });
}

pub fn check_activity_deadline_live(remaining: Option<(u64, u32)>) {
    let live = activity_deadline_live(remaining);
    assert(remaining is None ==> !live); // checks activity_deadline_live_rule with check_activity_deadline_live in activity_deadline_expires_at_equality
    let expired = activity_deadline_live(Some((0, 0)));
    let last_nano = activity_deadline_live(Some((0, 1)));
    let whole_second = activity_deadline_live(Some((1, 0)));
    assert(!expired && last_nano && whole_second);
}

pub fn check_activity_reusable_batch(batch: u32, result: u32) {
    let reused = activity_reusable_batch(Some((batch, Some(result))));
    assert(reused == Some((batch, result))); // checks activity_reusable_batch_rule with check_activity_reusable_batch in activity_reusable_batch_requires_the_retained_live_result
    let stale = activity_reusable_batch::<u32,u32>(Some((batch, None)));
    let missing = activity_reusable_batch::<u32,u32>(None);
    let exact = activity_reusable_batch(Some((17u32, Some(23u8))));
    assert(stale is None && missing is None && exact == Some((17, 23)));
}

pub fn check_marketplace_list_collections(kind: cma_platform::profiles::MarketplaceKind) {
    use cma_platform::profiles::MarketplaceKind::{Agent, Sandbox, Workspace};
    let chosen = marketplace_list_collections(Some(kind));
    assert(chosen@[0] == Some(kind) && chosen@[1] is None && chosen@[2] is None); // checks marketplace_list_collections_rule with check_marketplace_list_collections in marketplace_list_selects_only_the_requested_collection
    let sandbox = marketplace_list_collections(Some(Sandbox));
    assert(sandbox@[0] == Some(Sandbox) && sandbox@[0] != Some(Agent) && sandbox@[1] is None);
    let all = marketplace_list_collections(None);
    assert(all@[0] == Some(Agent) && all@[1] == Some(Workspace) && all@[2] == Some(Sandbox));
}

pub fn check_marketplace_list_visibility<T>(schema: i64, held: &[T], search: Option<&str>) {
    proof { reveal_strlit("public"); reveal_strlit("string"); reveal_strlit("title"); reveal_strlit(""); }
    let plan = marketplace_list_visibility(schema, held, search);
    assert(plan.internal); // checks marketplace_list_visibility_rule with check_marketplace_list_visibility in marketplace_list_filter_preserves_holds_search_and_publication_predicates
    assert(plan.schema == schema && plan.visibility@ == "public"@ && plan.published_after == 0);
    assert(plan.published_at_type@ == "string"@);
    assert(held@.len() > 0 ==> match plan.excluded_holds { Some(holds) => holds@ == held@, None => false });
    let literal = marketplace_list_visibility(8, &[17u32, 23], Some("title"));
    assert(match literal.excluded_holds { Some(holds) => holds@[0] == 17 && holds@[1] == 23, None => false });
    assert(match literal.search { Some(text) => text@ == "title"@, None => false });
    let empty = marketplace_list_visibility(8, &[] as &[u32], Some(""));
    assert(empty.search is None && empty.excluded_holds is None);
}

pub fn check_activity_stored_readback(version: i64, envelope: &str, record: &str) {
    proof { reveal_strlit("act_requested"); reveal_strlit("act_other"); }
    let retained = activity_stored_readback(version, Some((envelope, record)));
    assert(retained ==> envelope@ == record@); // checks activity_stored_readback_rule with check_activity_stored_readback in activity_readback_keeps_the_existing_point_and_batch_schema_guards
    let point = activity_stored_readback(1, None);
    let original = activity_stored_readback(1, Some(("act_requested", "act_requested")));
    let replaced = activity_stored_readback(1, Some(("act_requested", "act_other")));
    let stale = activity_stored_readback(0, Some(("act_requested", "act_requested")));
    assert(point && original && !replaced && !stale);
}

pub fn check_activity_pending_write_values(id: &str) {
    proof {
        reveal_strlit("act_copy");
        reveal_strlit("failed");
        reveal_strlit("succeeded");
        reveal_strlit("int");
        reveal_strlit("long");
        reveal_strlit("outcome_unconfirmed");
    }
    let guard = activity_pending_write_values(id, "outcome_unconfirmed");
    assert(guard.status@ == "failed"@); // checks activity_pending_write_values_rule with check_activity_pending_write_values in activity_pending_write_checks_exact_id_and_unconfirmed_outcome
    assert(guard.id@ == id@ && guard.schema == 1);
    assert(guard.schema_types@[0]@ == "int"@ && guard.schema_types@[1]@ == "long"@);
    assert(guard.code@ == "outcome_unconfirmed"@ && guard.status@ != "succeeded"@);
    let literal = activity_pending_write_values("act_copy", "outcome_unconfirmed");
    assert(literal.id@ == "act_copy"@);
}

pub fn check_activity_duration_millis(seconds: u64, nanos: u32) {
    let millis = activity_duration_millis(seconds, nanos);
    assert(millis as int >= seconds as int * 1_000); // checks activity_duration_millis_rule with check_activity_duration_millis in activity_duration_keeps_full_millisecond_precision
    let before_tick = activity_duration_millis(7, 999_999);
    let next_tick = activity_duration_millis(7, 1_000_000);
    let maximum = activity_duration_millis(u64::MAX, 999_999_999);
    assert(before_tick == 7_000 && next_tick == 7_001);
    assert(maximum as int == u64::MAX as int * 1_000 + 999);
}

}
