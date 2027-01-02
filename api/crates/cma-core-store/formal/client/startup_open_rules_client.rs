use cma_core_store::startup_open_rules::*;
use cma_operation_runner::fenced_timeout::start_agent_rules::StartupProvenance;
use vstd::prelude::*;

verus! {
    fn check_startup_open_pin() {
        proof {
            reveal_strlit("sandbox");
            reveal_strlit("workspace");
            reveal_strlit("home");
            reveal_strlit("other home");
            reveal_strlit("prior boot");
            reveal_strlit("current boot");
        }
        let current = StartupProvenance {
            sandbox: "sandbox", workspace: Some("workspace"), home: "home",
            generation: 3, boot: "current boot", origin: 7,
        };
        let prior = StartupProvenance { generation: 2, boot: "prior boot", ..current };
        let same_generation = StartupProvenance { generation: 3, ..prior };
        let future = StartupProvenance { generation: 4, ..current };
        let changed_home = StartupProvenance { home: "other home", ..prior };
        let absent = startup_open_pin(None, current);
        let exact = startup_open_pin(Some(current), current);
        let closed = startup_open_pin(Some(prior), current);
        let conflict = startup_open_pin(Some(same_generation), current);
        let invalid = startup_open_pin(Some(future), current);
        let foreign = startup_open_pin(Some(changed_home), current);
        assert(absent is Absent && exact is Current && closed is Closed && conflict is Conflict && invalid is Corrupt && foreign is Corrupt); // checks startup_open_pin_result with startup_open_rules_client::check_startup_open_pin in startup_open_rules::startup_open_pin_classifies_receiver_generations
    }

    fn skill_failure() {
        let (class, detail) = startup_skill_failure_fields(StartupSkillDisposition::Invalid);
        assert((class@, detail@) == ("agent_skill_invalid"@, "Resolved Agent skill material is invalid"@));
        let (class, detail) = startup_skill_failure_fields(StartupSkillDisposition::Missing);
        assert((class@, detail@) == ("agent_skill_material_missing"@, "The retained Agent home has no pinned skill material"@)); // checks startup_skill_failure_result with startup_open_rules_client::skill_failure in startup_open_rules::startup_skill_failure_keeps_classes_and_messages
        let (class, detail) = startup_skill_failure_fields(StartupSkillDisposition::NotFound);
        assert((class@, detail@) == ("agent_skill_not_found"@, "An Agent profile skill is unavailable"@));
    }

    fn command_origin(operation: &str, recorded: u64, current: u64) {
        if startup_command_origin_valid(operation, recorded, current) {
            assert(1 <= recorded < current);
        }
        proof { reveal_strlit("start"); }
        let before = startup_command_origin_valid("start", 3, 4);
        assert(before);
        let current = startup_command_origin_valid("start", 4, 4);
        assert(!current); // checks startup_command_origin_result with startup_open_rules_client::command_origin in startup_open_rules::startup_command_origin_requires_a_strict_predecessor
    }

    fn checkout(expected: Option<&str>, effect: &str, digest: &[u8], detail: &str) {
        if startup_checkout_refusal_matches(expected, effect, digest, detail) {
            assert(digest@.len() == 64);
            assert(expected matches Some(key) && key@ == effect@);
        }
        proof { reveal_strlit("retained"); }
        let valid = startup_checkout_refusal_matches(Some("open"), "open", &[b'A'; 64], "retained");
        assert(valid);
        let missing = startup_checkout_refusal_matches(None, "open", &[b'A'; 64], "retained");
        assert(!missing); // checks startup_checkout_refusal_result with startup_open_rules_client::checkout in startup_open_rules::startup_checkout_refusal_checks_the_original_effect_and_both_hex_cases
    }

    fn checkout_failure(detail: &str) {
        let (class, _, text) = startup_checkout_failure_fields(detail);
        assert(class@ == "agent_runtime_rejected"@);
        assert(text@ == detail@);
        let (_, prefix, _) = startup_checkout_failure_fields("sandbox checkout retained");
        assert(prefix@ == "agent_worktree_checkout_retained: "@); // checks startup_checkout_failure_result with startup_open_rules_client::checkout_failure in startup_open_rules::startup_checkout_failure_preserves_the_supplied_detail
    }
    fn is_fixture_null(value: &i32) -> (null: bool)
        ensures null == (*value == 0)
    { *value == 0 }

    fn same_bson_value(left: &i32, right: &i32) -> (same: bool)
        ensures same == (*left == *right)
    { *left == *right }

    fn same_material(left: &[i32], right: &[i32]) -> (same: bool)
        ensures same == (left@.len() == right@.len() && (left@.len() == 0 || left@[0] == right@[0]))
    {
        left.len() == right.len() && (left.is_empty() || left[0] == right[0])
    }

    fn record_skill(value: i32) {
        let encoded = startup_record_skill(Some(&value), is_fixture_null);
        assert(value != 0 ==> encoded == Some(&value));
        let zero = 0;
        let absent = startup_record_skill(Some(&zero), is_fixture_null);
        assert(absent.is_none()); // checks startup_record_skill_result with startup_open_rules_client::record_skill in startup_open_rules::startup_record_skill_preserves_only_the_non_null_value
    }

    fn runtime_provenance(generation: Option<u64>, boot: &[u8]) {
        let retained = startup_runtime_provenance(generation, boot);
        if let Some(g) = retained {
            assert(generation == Some(g) && g > 0);
            assert(boot@.len() == 32);
        }
        let valid = startup_runtime_provenance(Some(12), &[b'f'; 32]);
        assert(valid == Some(12));
        let zero = startup_runtime_provenance(Some(0), &[b'f'; 32]);
        assert(zero.is_none()); // checks startup_runtime_provenance_result with startup_open_rules_client::runtime_provenance in startup_open_rules::startup_provenance_requires_a_positive_generation_and_lowercase_boot
        let uppercase: &[u8] = &[b'F'; 32];
        assert(uppercase@[0] == b'F');
        let refused = startup_runtime_provenance(Some(12), uppercase);
        assert(refused.is_none());
    }

    fn attachment(runtime: &str, provision: u64, authority: u64, generation: u64) {
        match startup_attachment_fields(Some(runtime), provision, "boot", "effect", authority, "conversation", generation) {
            Ok(fields) => {
                assert(fields.runtime_id@ == runtime@);
                assert((fields.generation as int, fields.authority_fence as int, fields.conversation_generation as int)
                    == (provision as int, authority as int, generation as int));
            },
            _ => {}
        }
        let valid = startup_attachment_fields(Some("runtime"), i64::MAX as u64, "boot", "effect", 17, "conversation", 19);
        assert(valid matches Ok(fields) && fields.generation == i64::MAX && fields.authority_fence == 17 && fields.conversation_generation == 19);
        let above = i64::MAX as u64 + 1;
        let first = startup_attachment_fields(Some("runtime"), 7, "boot", "effect", above, "conversation", above + 1);
        assert(first matches Err(StartupAttachmentError::Unsigned(value)) && value == above); // checks startup_attachment_result with startup_open_rules_client::attachment in startup_open_rules::startup_attachment_fields_keep_int64_bounds_and_refusal_order
    }

    fn target(expected_name: &str, observed_name: &str) {
        let expected = StartupOpenTarget { effect: "op", agent: "agt", workspace: "workspace", worktree: expected_name, base: Some("commit") };
        let observed = StartupOpenTarget { effect: "op", agent: "agt", workspace: "workspace", worktree: observed_name, base: Some("commit") };
        let accepted = startup_open_target_matches(expected, observed);
        assert(accepted == (expected_name@ == observed_name@)); // checks startup_open_target_result with startup_open_rules_client::target in startup_open_rules::startup_replay_requires_all_original_target_fields
        let expected = StartupOpenTarget { effect: "op", agent: "agt", workspace: "workspace", worktree: "wt-1", base: Some("commit") };
        let observed = StartupOpenTarget { effect: "op", agent: "agt", workspace: "workspace", worktree: "wt-1", base: None };
        let absent = startup_open_target_matches(expected, observed);
        assert(!absent);
    }

    fn material(pinned: &[i32], supplied: &[i32], retained: &[i32]) {
        let first: &[i32] = &[1i32];
        let next: &[i32] = &[2i32];
        let selected = startup_skill_material(Some(first), Some(next), None);
        assert(selected == Some(first));
        let selected = startup_skill_material(Some(pinned), Some(supplied), Some(retained));
        assert(selected == Some(pinned)); // checks startup_skill_material_result with startup_open_rules_client::material in startup_open_rules::startup_skill_material_uses_persisted_then_supplied_then_retained
        let selected = startup_skill_material(None, Some(supplied), Some(retained));
        assert(selected == Some(supplied));
        let absent = startup_skill_material::<i32>(None, None, None);
        assert(absent.is_none());
    }

    fn agreement() {
        let chosen: &[i32] = &[3i32];
        let retained: &[i32] = &[4i32];
        let equal = startup_skill_material_agrees(Some(chosen), None, chosen, same_material);
        assert(equal);
        let different = startup_skill_material_agrees(None, Some(retained), chosen, same_material);
        assert(!different); // checks startup_skill_agreement_result with startup_open_rules_client::agreement in startup_open_rules::startup_skill_material_refuses_an_independent_retained_disagreement
    }

    fn archive(expected_digest: &str, observed_digest: &str) {
        let expected = StartupSkillArchive { id: "skill", version: Some("v1"), archive_sha256: expected_digest };
        let observed = StartupSkillArchive { id: "skill", version: Some("v1"), archive_sha256: observed_digest };
        let accepted = startup_skill_archive_matches(expected, observed);
        assert(accepted == (expected_digest@ == observed_digest@)); // checks startup_skill_archive_result with startup_open_rules_client::archive in startup_open_rules::startup_skill_archive_requires_the_original_id_version_and_digest
        let expected = StartupSkillArchive { id: "skill", version: Some("v1"), archive_sha256: "abc" };
        let observed = StartupSkillArchive { id: "skill", version: None, archive_sha256: "abc" };
        let absent = startup_skill_archive_matches(expected, observed);
        assert(!absent);
    }

    fn skill_count(selected: usize, runtime: usize) {
        let exact = startup_skill_count_matches(selected, runtime);
        assert(exact == (selected == runtime));
        let valid = startup_skill_count_matches(2, 2);
        assert(valid);
        let extra = startup_skill_count_matches(1, 2);
        assert(!extra); // checks startup_skill_count_result with startup_open_rules_client::skill_count in startup_open_rules::startup_skill_count_requires_equal_lengths
    }

    fn legacy_count(left: usize, right: usize) {
        let count = startup_legacy_skill_count(left, right);
        assert(count <= left && count <= right);
        let count = startup_legacy_skill_count(2, 1);
        assert(count == 1); // checks startup_legacy_skill_count_result with startup_open_rules_client::legacy_count in startup_open_rules::startup_legacy_skill_count_uses_only_complete_pairs
    }

    fn checkout_lease() {
        let fencing = startup_checkout_lease_allowed(true, true);
        assert(fencing);
        let executing = startup_checkout_lease_allowed(true, false);
        assert(!executing); // checks startup_checkout_lease_result with startup_open_rules_client::checkout_lease in startup_open_rules::startup_checkout_lease_needs_both_startup_and_rollback
        let foreign = startup_checkout_lease_allowed(false, true);
        assert(!foreign);
    }

    fn legacy_fields() {
        let id = 42i32;
        let fields = startup_legacy_skill_fields(7i32, &id, Some("v1"), "archive");
        assert(fields matches Some(f) && f.name.is_none() && f.source == 7 && *f.id == 42); // checks startup_legacy_skill_fields_result with startup_open_rules_client::legacy_fields in startup_open_rules::startup_legacy_skill_archive_has_no_display_name
        let absent = startup_legacy_skill_fields(7i32, &id, None, "archive");
        assert(absent.is_none());
    }

    fn retained_bson(observed: i32, expected: i32) {
        let same = startup_retained_bson_matches(Some(&observed), &expected, same_bson_value);
        assert(same == (observed == expected)); // checks startup_retained_bson_result with startup_open_rules_client::retained_bson in startup_open_rules::startup_bson_pin_requires_the_original_value
        let absent = startup_retained_bson_matches(None, &expected, same_bson_value);
        assert(!absent);
    }

    fn archives() {
        proof { reveal_strlit("one"); reveal_strlit("other"); }
        assert("one"@.len() != "other"@.len());
        let one = StartupSkillArchive { id: "one", version: Some("v1"), archive_sha256: "abc" };
        let other = StartupSkillArchive { id: "other", version: Some("v1"), archive_sha256: "abc" };
        let same = startup_skill_archives_match(&[one, other], &[one, other]);
        let swapped = startup_skill_archives_match(&[one, other], &[other, one]);
        let rest = startup_skill_archives_match(&[one], &[one, other]);
        proof {
            let (left, right) = ([one, other], [other, one]);
            assert(left@[0] == one && right@[0] == other);
            assert(!startup_skill_archive_result(left@[0], right@[0], true));
        }
        assert(same && !swapped && !rest); // checks startup_skill_archives_result with startup_open_rules_client::archives in startup_open_rules::startup_skill_archives_are_compared_in_order_without_a_rest
    }

    fn skill_pin() {
        let pinned: [i32; 1] = [2];
        let changed: [i32; 1] = [3];
        let all = startup_skill_pin_accepted(Some(pinned.as_slice()), None, pinned.as_slice(), same_material, || -> (r: Result<(), u8>) ensures r == Ok::<(), u8>(()) { Ok(()) }, || -> (r: bool) ensures r { true });
        let material = startup_skill_pin_accepted(Some(changed.as_slice()), None, pinned.as_slice(), same_material, || -> (r: Result<(), u8>) ensures r == Ok::<(), u8>(()) { Ok(()) }, || -> (r: bool) ensures r { true });
        let policy = startup_skill_pin_accepted(Some(pinned.as_slice()), None, pinned.as_slice(), same_material, || -> (r: Result<(), u8>) ensures r == Err::<(), u8>(1) { Err(1) }, || -> (r: bool) ensures r { true });
        let archive = startup_skill_pin_accepted(Some(pinned.as_slice()), None, pinned.as_slice(), same_material, || -> (r: Result<(), u8>) ensures r == Ok::<(), u8>(()) { Ok(()) }, || -> (r: bool) ensures !r { false });
        assert(all && !material && !policy && !archive); // checks startup_skill_pin_result with startup_open_rules_client::skill_pin in startup_open_rules::startup_skill_pin_needs_its_material_the_policy_and_the_archives
    }

    fn pin_replay() {
        let all = startup_pin_replays(true, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(true) { Ok(true) }, || -> (r: bool) ensures r { true }, || -> (r: Result<u8, u8>) ensures r == Ok::<u8, u8>(1) { Ok(1) });
        let provenance = startup_pin_replays(false, || -> (r: Result<bool, u8>) ensures r == Err::<bool, u8>(3) { Err(3) }, || -> (r: bool) ensures r { true }, || -> (r: Result<u8, u8>) ensures r == Ok::<u8, u8>(1) { Ok(1) });
        let broken = startup_pin_replays(true, || -> (r: Result<bool, u8>) ensures r == Err::<bool, u8>(3) { Err(3) }, || -> (r: bool) ensures r { true }, || -> (r: Result<u8, u8>) ensures r == Ok::<u8, u8>(1) { Ok(1) });
        let changed = startup_pin_replays(true, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(false) { Ok(false) }, || -> (r: bool) ensures r { true }, || -> (r: Result<u8, u8>) ensures r == Ok::<u8, u8>(1) { Ok(1) });
        let target = startup_pin_replays(true, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(true) { Ok(true) }, || -> (r: bool) ensures !r { false }, || -> (r: Result<u8, u8>) ensures r == Ok::<u8, u8>(1) { Ok(1) });
        let selection = startup_pin_replays(true, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(true) { Ok(true) }, || -> (r: bool) ensures r { true }, || -> (r: Result<u8, u8>) ensures r == Err::<u8, u8>(1) { Err(1) });
        let no = Ok::<bool, u8>(false);
        assert(all == Ok::<bool, u8>(true) && provenance == no && changed == no && broken == Err::<bool, u8>(3) && target == no && selection == no); // checks startup_pin_replay_result with startup_open_rules_client::pin_replay in startup_open_rules::startup_pin_replays_only_when_every_answer_holds_in_order
    }

    fn a_vague_answer_is_refused_only_where_it_is_asked(list: &[i32]) {
        let equal = |left: &[i32], right: &[i32]| -> (r: bool) ensures r || !r { true };
        assert(!single_material_answer(equal, Some(list), list));
        let skills = || -> (r: Result<bool, u8>) ensures r is Ok || r is Err { Ok(true) };
        assert(skills.ensures((), Ok::<bool, u8>(true)) && skills.ensures((), Ok::<bool, u8>(false)));
        let target = || -> (r: bool) ensures r { true };
        let selection = || -> (r: Result<u8, u8>) ensures r == Ok::<u8, u8>(1) { Ok(1) };
        assert(!startup_pin_replay_answers(skills, target, selection));
        let unread = startup_pin_replays(false, skills, target, selection);
        assert(unread == Ok::<bool, u8>(false));
    }

    /// The same skill pin has one answer.
    proof fn a_skill_pin_has_one_answer<'a, T, E, F, S, A>(
        supplied: Option<&'a [T]>, retained: Option<&'a [T]>, material: &'a [T], equal: F, selection: S, archives: A, one: bool, other: bool,
    )
        where F: Fn(&'a [T], &'a [T]) -> bool, S: FnOnce() -> Result<(), E>, A: FnOnce() -> bool
        requires
            startup_skill_pin_answers(supplied, retained, material, equal, selection, archives),
            startup_skill_pin_result(supplied, retained, material, equal, selection, archives, one),
            startup_skill_pin_result(supplied, retained, material, equal, selection, archives, other),
        ensures
            one == other,
    {
    }

    /// The same replay has one answer, an error included.
    proof fn a_replayed_pin_has_one_answer<V, E, R, S, T, C>(
        provenance: bool, skills: S, target: T, selection: C, one: Result<bool, E>, other: Result<bool, E>,
    )
        where S: FnOnce() -> Result<bool, E>, T: FnOnce() -> bool, C: FnOnce() -> Result<V, R>
        requires
            provenance ==> startup_pin_replay_answers(skills, target, selection),
            startup_pin_replay_result(provenance, skills, target, selection, one),
            startup_pin_replay_result(provenance, skills, target, selection, other),
        ensures
            one == other,
    {
    }

    fn a_vague_value_is_no_answer(value: i32) {
        let null = |value: &i32| -> (r: bool) ensures r || !r { true };
        assert(!single_null_answer(null, &value));
        let same = |left: &i32, right: &i32| -> (r: bool) ensures r || !r { true };
        assert(!single_bson_answer(same, &value, &value));
        let absent = startup_record_skill(None, null);
        let unread = startup_retained_bson_matches(None, &value, same);
        assert(absent.is_none() && !unread);
    }

    /// The same stored value has one answer.
    proof fn a_recorded_skill_has_one_answer<'a, T, F: Fn(&'a T) -> bool>(
        stored: Option<&'a T>, is_null: F, one: Option<&'a T>, other: Option<&'a T>,
    )
        requires
            startup_record_answers(stored, is_null),
            startup_record_skill_result(stored, is_null, one),
            startup_record_skill_result(stored, is_null, other),
        ensures
            one == other,
    {
    }

    /// The same lists have one answer.
    proof fn a_skill_agreement_has_one_answer<'a, T, F: Fn(&'a [T], &'a [T]) -> bool>(
        supplied: Option<&'a [T]>, retained: Option<&'a [T]>, material: &'a [T], equal: F, one: bool, other: bool,
    )
        requires
            startup_material_answers(supplied, retained, material, equal),
            startup_skill_agreement_result(supplied, retained, material, equal, one),
            startup_skill_agreement_result(supplied, retained, material, equal, other),
        ensures
            one == other,
    {
    }

    /// The same stored value has one answer.
    proof fn a_stored_value_has_one_answer<'a, T, F: Fn(&'a T, &'a T) -> bool>(
        observed: Option<&'a T>, expected: &'a T, equal: F, one: bool, other: bool,
    )
        requires
            startup_bson_answers(observed, expected, equal),
            startup_retained_bson_result(observed, expected, equal, one),
            startup_retained_bson_result(observed, expected, equal, other),
        ensures
            one == other,
    {
    }
}
