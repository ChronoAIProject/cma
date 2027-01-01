use cma_core_store::agent_access_requests::collections::{byte_order_matches, first_divergence, same_prefix};
use cma_core_store::agent_commands::targeted_control::rules::{
    control_holds_runtime, control_keeps_source, control_start, missing_control, next_control,
    stop_deadline, stop_is_live, ControlEnd, ControlMode, ControlStart, MissingControl,
    NextControl, ObservedRevision, StopDeadline,
};
use vstd::{
    prelude::*,
    utf8::{encode_utf8, is_ascii_chars, is_ascii_chars_encode_utf8},
};

verus! {
    pub fn a_bound_control_writes_its_fence_first() {
        let bound = control_start(true);
        let other = control_start(false);
        assert(bound == ControlStart::WriteFirst && other == ControlStart::ReadFirst); // checks control_start_rule with targeted_control_client::a_bound_control_writes_its_fence_first in targeted_control::a_bound_control_writes_its_fence_first
    }

    pub fn an_uncertain_commit_is_never_repeated(certainly_aborted: bool) {
        let driver = next_control(ControlEnd::Driver { certainly_aborted });
        let aborted = next_control(ControlEnd::CommitAborted);
        let uncertain = next_control(ControlEnd::CommitUncertain);
        assert((driver == NextControl::Again) == certainly_aborted && (driver == NextControl::Unavailable) == !certainly_aborted && aborted == NextControl::Again && uncertain == NextControl::Unavailable); // checks control_attempt_rule with targeted_control_client::an_uncertain_commit_is_never_repeated in targeted_control::an_uncertain_commit_is_never_repeated
    }

    pub fn a_repeat_keeps_the_kind_of_its_control(promotes: bool, promoted: bool) {
        let reserved = control_keeps_source(ControlMode::Reserve, promotes, promoted);
        let found = control_keeps_source(ControlMode::Lookup, promotes, promoted);
        let inspected = control_keeps_source(ControlMode::Inspect, promotes, promoted);
        assert(reserved == (promotes == promoted) && found && inspected); // checks control_source_rule with targeted_control_client::a_repeat_keeps_the_kind_of_its_control in targeted_control::a_repeat_keeps_the_kind_of_its_control
    }

    pub fn an_older_revision_is_never_admitted(expected: u64, has_presentation: bool) {
        let seen = ObservedRevision { expected, current: 9, output_floor: Some(7), has_presentation };
        let found = missing_control(ControlMode::Lookup, seen);
        let reserved = missing_control(ControlMode::Reserve, seen);
        let inspected = missing_control(ControlMode::Inspect, seen);
        let unproved = missing_control(ControlMode::Inspect, ObservedRevision { expected: 8, current: 9, output_floor: None, has_presentation });
        assert(found == (MissingControl::Missing { fenced: true }) && reserved == (MissingControl::Reserve { output_advanced: 7 <= expected && expected < 9 }) && (expected < 7 ==> inspected == MissingControl::NeverAdmitted) && (7 <= expected && expected < 9 ==> inspected == (MissingControl::MissingAfterOutput { fenced: !has_presentation })) && (expected == 9 ==> inspected == (MissingControl::Missing { fenced: !has_presentation })) && (expected > 9 ==> inspected == (MissingControl::Missing { fenced: true })) && unproved == MissingControl::NeverAdmitted); // checks missing_control_rule with targeted_control_client::an_older_revision_is_never_admitted in targeted_control::an_older_revision_is_never_admitted
    }

    pub fn a_stop_reaches_only_its_own_runtime(sent_to: u64, running: u64) {
        let stop = control_holds_runtime(true, Some(sent_to), Some(running));
        let unsent = control_holds_runtime(true, None, Some(running));
        let stopped = control_holds_runtime(true, Some(sent_to), None);
        let answer = control_holds_runtime(false, Some(sent_to), None);
        assert(stop == (sent_to == running) && !unsent && !stopped && answer); // checks control_runtime_rule with targeted_control_client::a_stop_reaches_only_its_own_runtime in targeted_control::a_stop_reaches_only_its_own_runtime
    }

    /// Texts of one digit are ordered as their digits.
    pub proof fn digits_precede(left: Seq<u8>, right: Seq<u8>)
        requires left.len() == 1, right.len() == 1,
        ensures byte_order_matches(left, right, true) <==> left[0] < right[0],
    {
        assert(same_prefix(left, right, 0));
        if left[0] < right[0] { assert(first_divergence(left, right, 0)); }
    }

    pub fn a_stop_ends_at_the_earlier_deadline() {
        proof {
            reveal_strlit("1"); reveal_strlit("2"); reveal_strlit("3");
            let (one, two, three) = (encode_utf8("1"@), encode_utf8("2"@), encode_utf8("3"@));
            assert(is_ascii_chars("1"@) && is_ascii_chars("2"@) && is_ascii_chars("3"@));
            is_ascii_chars_encode_utf8("1"@); is_ascii_chars_encode_utf8("2"@); is_ascii_chars_encode_utf8("3"@);
            assert(one =~= seq![49u8] && two =~= seq![50u8] && three =~= seq![51u8]);
            digits_precede(one, one); digits_precede(one, two); digits_precede(one, three);
            digits_precede(two, one); digits_precede(two, two); digits_precede(two, three); digits_precede(three, two);
        }
        let past = stop_deadline("1", "2", "3");
        let now = stop_deadline("2", "2", "3");
        let soon = stop_deadline("2", "1", "3");
        let at_limit = stop_deadline("2", "1", "2");
        let late = stop_deadline("3", "1", "2");
        assert(past == StopDeadline::Passed && now == StopDeadline::Passed && soon == StopDeadline::Requested && at_limit == StopDeadline::Requested && late == StopDeadline::Limit); // checks stop_deadline_rule with targeted_control_client::a_stop_ends_at_the_earlier_deadline in targeted_control::a_stop_ends_at_the_earlier_deadline
    }

    pub fn an_expired_stop_is_not_committed(expired: bool) {
        let stop = stop_is_live(true, expired);
        let answer = stop_is_live(false, expired);
        assert(stop == !expired && answer); // checks live_stop_rule with targeted_control_client::an_expired_stop_is_not_committed in targeted_control::an_expired_stop_is_not_committed
    }
}
