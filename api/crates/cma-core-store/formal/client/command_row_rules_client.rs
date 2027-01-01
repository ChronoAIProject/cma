use cma_core_store::agent_commands::command_row_rules::*;
use vstd::prelude::*;

verus! {
    fn integer(signed: i32) {
        let narrow = command_integer(CommandInteger::Int32(signed));
        assert(narrow == Some(signed as i64));
        let wide = command_integer(CommandInteger::Int64(i64::MAX));
        assert(wide == Some(i64::MAX));
        let refused = command_integer(CommandInteger::Other);
        assert(refused.is_none()); // checks command_integer_result with command_row_rules_client::integer in command_row_authority::command_bson_integers_keep_width_and_optional_presence
    }

    fn optional(value: u64) {
        let present = command_optional_unsigned(Some(Some(value)));
        assert(present == Some(Some(value)));
        let absent = command_optional_unsigned(None);
        let bad = command_optional_unsigned(Some(None));
        assert(absent == Some(None) && bad.is_none()); // checks command_optional_unsigned_result with command_row_rules_client::optional in command_row_authority::command_bson_integers_keep_width_and_optional_presence
    }

    fn status(outer: &str, nested: &str) {
        let result = command_status_projection(outer, Some(nested));
        assert(result.is_none() <==> outer@ != nested@);
        proof { reveal_strlit("running"); reveal_strlit("in_progress"); }
        let accepted = command_status_projection("running", Some("running"));
        let mismatch = command_status_projection("running", Some("in_progress"));
        assert((accepted matches Some(status) && status@ == "in_progress"@) && mismatch.is_none()); // checks command_status_projection_result with command_row_rules_client::status in command_row_authority::command_status_requires_matching_mirrors_and_preserves_write_order
    }

    fn interruption(cursor: i64, receipt: u64) {
        let allowed = command_interruption_matches(Some(1), Some(cursor), receipt, true, false);
        assert(allowed <==> receipt as int <= cursor as int);
        let exact = command_interruption_matches(Some(1), Some(11), 11, true, false);
        let stale = command_interruption_matches(Some(1), Some(10), 11, true, false);
        let no_fence = command_interruption_matches(Some(0), Some(11), 11, true, false);
        assert(exact && !stale && !no_fence); // checks command_interruption_result with command_row_rules_client::interruption in command_row_authority::command_interruption_requires_the_positive_fence_and_original_cursor
    }

    fn guard(input: bool, terminal: bool, dispatched: bool) {
        let guarded = command_guarded_input(input, terminal, dispatched);
        assert(guarded ==> input && !terminal && !dispatched);
        let retained = command_guarded_input(true, false, false);
        let dispatched = command_guarded_input(true, false, true);
        assert(retained && !dispatched); // checks command_guarded_input_result with command_row_rules_client::guard in command_row_authority::queued_command_input_requires_the_exact_int32_marker_and_retained_text
    }

    fn marker_value(required: bool) {
        let selected = command_queued_marker_value(required);
        assert(selected.is_some() == required);
        let present = command_queued_marker_value(true);
        let missing = command_queued_marker_value(false);
        assert(present == Some(1) && missing.is_none()); // checks command_queued_marker_value_result with command_row_rules_client::marker_value in command_row_authority::queued_command_input_requires_the_exact_int32_marker_and_retained_text
    }

    fn marker() {
        let needed = command_queued_marker_matches(QueuedMarker::Present(CommandInteger::Int32(1)), true);
        let wide = command_queued_marker_matches(QueuedMarker::Present(CommandInteger::Int64(1)), true);
        let missing = command_queued_marker_matches(QueuedMarker::Missing, true);
        let absent = command_queued_marker_matches(QueuedMarker::Missing, false);
        assert(needed && !wide && !missing && absent); // checks command_queued_marker_result with command_row_rules_client::marker in command_row_authority::queued_command_input_requires_the_exact_int32_marker_and_retained_text
    }

    fn sidecar(budget: i32) {
        let selected = command_failure_sidecar(CommandFailureKind::Budget(budget));
        assert(selected matches CommandFailureSidecar::Budget(reason) && reason == budget);
        let capacity = command_failure_sidecar::<i32>(CommandFailureKind::Capacity);
        let absent = command_failure_sidecar::<i32>(CommandFailureKind::Other);
        assert((capacity matches CommandFailureSidecar::Capacity(label) && label@ == "session_capacity_unavailable"@) && absent is None); // checks command_failure_sidecar_result with command_row_rules_client::sidecar in command_row_authority::command_failure_sidecars_keep_legacy_storage_and_refuse_conflicts
    }

    fn restore(dispatched: bool) {
        let budget = command_failure_restore_allowed(StoredFailureSidecar::Budget, true, dispatched, true);
        let exact = command_failure_restore_allowed(StoredFailureSidecar::Capacity(Some("session_capacity_unavailable")), true, false, true);
        let malformed = command_failure_restore_allowed(StoredFailureSidecar::Capacity(None), true, false, true);
        let already_restored = command_failure_restore_allowed(StoredFailureSidecar::Budget, true, false, false);
        assert(budget == !dispatched && exact && !malformed && !already_restored); // checks command_failure_restore_result with command_row_rules_client::restore in command_row_authority::command_failure_sidecars_keep_legacy_storage_and_refuse_conflicts
    }

    fn mirror(field: &str) {
        let selection = command_mirror(field);
        assert((selection is Exact) ==> field@ != "status"@ && field@ != "record"@);
        proof { reveal_strlit("record"); reveal_strlit("status"); reveal_strlit("revision"); }
        let aggregate = command_mirror("record");
        let status = command_mirror("status");
        let revision = command_mirror("revision");
        assert(aggregate is Aggregate && status is NormalizedStatus && revision is Exact); // checks command_mirror_result with command_row_rules_client::mirror in command_row_authority::command_readback_refuses_changed_mirrors_and_unexpected_external_event
    }

    fn status_mirror(expected: &str, stored: &str) {
        let equal = command_status_mirror_matches(Some(stored), expected);
        assert(equal <==> expected@ == stored@);
        let exact = command_status_mirror_matches(Some("queued"), "queued");
        let missing = command_status_mirror_matches(None, "queued");
        assert(exact && !missing); // checks command_status_mirror_result with command_row_rules_client::status_mirror in command_row_authority::command_readback_refuses_changed_mirrors_and_unexpected_external_event
    }

    fn same_number(left: &i32, right: &i32) -> (same: bool)
        ensures same == (*left == *right)
    { *left == *right }

    fn exact_mirror(expected: i32, stored: i32) {
        let equal = command_exact_mirror_matches(Some(&expected), Some(&stored), same_number);
        assert(equal == (expected == stored));
        let empty = command_exact_mirror_matches::<i32, _>(None, None, same_number);
        let missing = command_exact_mirror_matches(Some(&5), None, same_number);
        assert(empty && !missing); // checks command_exact_mirror_result with command_row_rules_client::exact_mirror in command_row_authority::command_readback_refuses_changed_mirrors_and_unexpected_external_event
    }

    fn every_mirror(last: i32) {
        proof { reveal_strlit("record"); reveal_strlit("status"); reveal_strlit("revision"); reveal_strlit("queued"); reveal_strlit("running"); }
        let (five, six) = (5, 6);
        let fields: &[MirroredField<'_, i32>] = &[
            MirroredField { name: "record", expected: &five, text: None, stored: Some(&six) },
            MirroredField { name: "status", expected: &five, text: Some("queued"), stored: Some(&six) },
            MirroredField { name: "revision", expected: &five, text: None, stored: Some(&last) },
        ];
        let absent: &[MirroredField<'_, i32>] = &[MirroredField { name: "revision", expected: &five, text: None, stored: None }];
        let agree = command_mirrors_agree((Some(&five), Some(&five)), fields, "queued", same_number);
        let event = command_mirrors_agree((Some(&five), None), fields, "queued", same_number);
        let status = command_mirrors_agree((None, None), fields, "running", same_number);
        let missing = command_mirrors_agree((None, None), absent, "queued", same_number);
        assert(fields@[1].name@ == "status"@ && fields@[2].name@ == "revision"@ && absent@[0].name@ == "revision"@);
        assert(agree == (last == 5) && !event && !status && !missing); // checks command_mirrors_result with command_row_rules_client::every_mirror in command_row_authority::command_readback_refuses_changed_mirrors_and_unexpected_external_event
    }

    fn writes(status: &str) {
        let writes = command_status_writes(status);
        assert((writes@[0] matches CommandStatusWrite::Outer { field, status: retained } && field@ == "status"@ && retained@ == status@) && (writes@[1] matches CommandStatusWrite::Nested { record, field, status: retained } && record@ == "record"@ && field@ == "status"@ && retained@ == status@)); // checks command_status_write_result with command_row_rules_client::writes in command_row_authority::command_status_requires_matching_mirrors_and_preserves_write_order
    }

    fn agent_id(id: &str) {
        let received = reconcile_agent_id(id);
        if let Some(accepted) = received {
            assert(accepted@ == id@);
        }
        proof { reveal_strlit(""); reveal_strlit("agt_one"); }
        let retained = reconcile_agent_id("agt_one");
        let empty = reconcile_agent_id("");
        assert((retained matches Some(value) && value@ == "agt_one"@) && empty.is_none()); // checks reconcile_agent_id_result with command_row_rules_client::agent_id in command_row_authority::reconcile_head_authority_requires_the_exact_nonempty_agent_and_sandbox
    }

    fn fixture_shard(_id: &str) -> (shard: u16)
        ensures shard == 19
    { 19 }

    fn sandbox_id() {
        proof { reveal_strlit("parent"); reveal_strlit("other"); }
        let retained = reconcile_sandbox_identity(Some("parent"), Some("parent"), Some(19), fixture_shard);
        let foreign = reconcile_sandbox_identity(Some("parent"), Some("other"), Some(19), fixture_shard);
        let wrong_shard = reconcile_sandbox_identity(Some("parent"), Some("parent"), Some(20), fixture_shard);
        assert((retained matches Some(value) && value@ == "parent"@) && foreign.is_none() && wrong_shard.is_none()); // checks reconcile_sandbox_identity_result with command_row_rules_client::sandbox_id in command_row_authority::reconcile_head_authority_requires_the_exact_nonempty_agent_and_sandbox
    }

    fn approval() {
        let absent = reconcile_working_without_approval(true, ReconcileApprovalPolicy::Absent);
        let present = reconcile_working_without_approval(true, ReconcileApprovalPolicy::Policy { approval_present: true });
        let malformed = reconcile_working_without_approval(true, ReconcileApprovalPolicy::Malformed);
        let stopped = reconcile_working_without_approval(false, ReconcileApprovalPolicy::Absent);
        assert(absent && !present && !malformed && !stopped); // checks reconcile_working_without_approval_result with command_row_rules_client::approval in command_row_authority::reconcile_head_authority_requires_the_exact_nonempty_agent_and_sandbox
    }

    fn dispatched_status_list() {
        let statuses = dispatched_statuses();
        assert(statuses@[0]@ == "running"@ && statuses@[1]@ == "in_progress"@ && statuses@[2]@ == "waiting_action"@); // checks dispatched_status_list_rule with command_row_rules_client::dispatched_status_list in command_row_authority::command_status_requires_matching_mirrors_and_preserves_write_order
    }

    fn runnable_status_list() {
        let statuses = runnable_statuses();
        let dispatched = dispatched_statuses();
        assert(statuses@[0]@ == "queued"@ && statuses@[1]@ == dispatched@[0]@ && statuses@[2]@ == dispatched@[1]@ && statuses@[3]@ == dispatched@[2]@); // checks runnable_status_list_rule with command_row_rules_client::runnable_status_list in command_row_authority::command_status_requires_matching_mirrors_and_preserves_write_order
    }

    fn claimable_status_list() {
        let statuses = claimable_statuses();
        assert(statuses@[0]@ == "queued"@ && statuses@[1]@ == "waiting_action"@); // checks claimable_status_list_rule with command_row_rules_client::claimable_status_list in command_row_authority::command_status_requires_matching_mirrors_and_preserves_write_order
    }

    /// The same inputs have one answer.
    proof fn command_exact_mirror_matches_has_one_answer<'a, T, F: Fn(&'a T, &'a T) -> bool>(
        expected: Option<&'a T>, stored: Option<&'a T>, equal: F, one: bool, other: bool,
    )
        requires
            forall |left: &'a T, right: &'a T| equal.requires((left, right)),
            (expected is Some && stored is Some) ==> cma_core_store::rules::single_answer(equal, (expected->Some_0, stored->Some_0)),
            command_exact_mirror_result(expected, stored, equal, one),
            command_exact_mirror_result(expected, stored, equal, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn command_mirrors_agree_has_one_answer<'a, T, F: Fn(&'a T, &'a T) -> bool + Copy>(
        event: (Option<&'a T>, Option<&'a T>), fields: &[MirroredField<'a, T>], projected: &str, equal: F, one: bool, other: bool,
    )
        requires
            forall |left: &'a T, right: &'a T| equal.requires((left, right)),
            (event.0 is Some && event.1 is Some) ==> cma_core_store::rules::single_answer(equal, (event.0->Some_0, event.1->Some_0)),
            forall |i: int| 0 <= i < fields@.len() && (#[trigger] fields@[i]).stored is Some
                ==> cma_core_store::rules::single_answer(equal, (fields@[i].expected, fields@[i].stored->Some_0)),
            command_mirrors_result(event, fields, projected, equal, one),
            command_mirrors_result(event, fields, projected, equal, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn reconcile_sandbox_identity_has_one_answer<'a, F: Fn(&'a str) -> u16>(
        outer: Option<&'a str>, nested: Option<&str>, shard: Option<u64>, shard_for: F, one: Option<&'a str>, other: Option<&'a str>,
    )
        requires
            forall |id: &'a str| shard_for.requires((id,)),
            outer is Some ==> one_shard_answer(shard_for, outer->Some_0),
            reconcile_sandbox_identity_result(outer, nested, shard, shard_for, one),
            reconcile_sandbox_identity_result(outer, nested, shard, shard_for, other),
        ensures
            one is Some <==> other is Some,
            one is Some ==> one->Some_0@ == other->Some_0@,
    {
    }
}
