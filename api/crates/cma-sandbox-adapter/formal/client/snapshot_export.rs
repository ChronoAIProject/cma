use vstd::prelude::*;

verus! {

pub fn check_snapshot_export_capture(seconds: Option<i64>, ready: bool, generation: u64) {
    use cma_sandbox_adapter::snapshot_export_capture;
    let actual = snapshot_export_capture(seconds, ready, generation);
    let ghost exact = if !ready || generation == 0 { None } else { seconds };
    assert(actual == exact); // checks snapshot_export_capture_rule with snapshot_export::check_snapshot_export_capture in snapshot_export::snapshot_export_clock_preserves_timestamp_and_refusal_order
    let retained = snapshot_export_capture(Some(-1), true, 1);
    let unfenced = snapshot_export_capture(Some(-1), true, 0);
    let copying = snapshot_export_capture(Some(0), false, 1);
    let unparsed = snapshot_export_capture(None, true, 1);
    assert(retained == Some(-1i64) && unfenced.is_none() && copying.is_none() && unparsed.is_none());
}

pub fn check_snapshot_export_clock(seconds: i64) {
    use cma_sandbox_adapter::snapshot_export_clock;
    let actual = snapshot_export_clock(seconds);
    let ghost exact = match actual {
        Some(value) => value as int == seconds as int,
        None => seconds < 0,
    };
    assert(exact); // checks snapshot_export_clock_rule with snapshot_export::check_snapshot_export_clock in snapshot_export::snapshot_export_clock_preserves_timestamp_and_refusal_order
    let epoch = snapshot_export_clock(0);
    let before_epoch = snapshot_export_clock(-1);
    let last = snapshot_export_clock(i64::MAX);
    assert(epoch == Some(0) && before_epoch.is_none() && last == Some(9223372036854775807u64));
}

pub fn check_snapshot_export_count(count: usize) {
    use cma_sandbox_adapter::snapshot_export_count_valid;
    let actual = snapshot_export_count_valid(count);
    assert(actual == (count < 257)); // checks snapshot_export_count_rule with snapshot_export::check_snapshot_export_count in snapshot_export::snapshot_export_conversation_authority_is_bounded_and_ordered
    let last = snapshot_export_count_valid(256);
    let overflow = snapshot_export_count_valid(257);
    assert(last && !overflow);
}

pub fn check_snapshot_export_agent(agent: &[u8]) {
    use cma_sandbox_adapter::snapshot_export_agent_valid;
    let actual = snapshot_export_agent_valid(agent);
    let ghost bytes = agent@;
    let ghost invalid = exists|i: int| 0 <= i < bytes.len() && {
        let byte = #[trigger] bytes[i];
        !(65 <= byte <= 90 || 97 <= byte <= 122 || 48 <= byte <= 57
            || byte == 46 || byte == 95 || byte == 45)
    };
    let ghost allowed = bytes.len() > 0 && bytes.len() < 65 && bytes[0] != 46 && !invalid;
    assert(actual == allowed); // checks snapshot_export_agent_rule with snapshot_export::check_snapshot_export_agent in snapshot_export::snapshot_export_conversation_authority_is_bounded_and_ordered
    let retained_bytes = [b'a'];
    let reserved_bytes = [b'.', b'a'];
    let retained = snapshot_export_agent_valid(retained_bytes.as_slice());
    let reserved = snapshot_export_agent_valid(reserved_bytes.as_slice());
    proof {
        assert(retained_bytes@ =~= seq![97u8]);
        assert(reserved_bytes@ =~= seq![46u8, 97u8]);
    }
    assert(retained && !reserved);
}

}
