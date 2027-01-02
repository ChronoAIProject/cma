use cma_usage::platform_write_rules::*;
use vstd::prelude::*;

verus! {

fn check_platform_turn_queues() {
    let mixed = vec![PlatformTurnLog::Other, PlatformTurnLog::Terminal, PlatformTurnLog::Started];
    let terminal = vec![PlatformTurnLog::Other, PlatformTurnLog::Terminal];
    let no_turn = vec![PlatformTurnLog::Other];
    let starts = platform_turn_queues(mixed.as_slice(), true);
    let sharded_terminal = platform_turn_queues(terminal.as_slice(), true);
    let period_terminal = platform_turn_queues(terminal.as_slice(), false);
    let unrelated = platform_turn_queues(no_turn.as_slice(), false);
    assert(starts); // checks platform_turn_queues_rule as platform_turn_queues with check_platform_turn_queues in platform_write::start_takes_the_platform_queue_even_when_sharded
    assert(!sharded_terminal && period_terminal && !unrelated);
}


fn check_platform_write_queues() {
    let admission = platform_write_queues(PlatformWriteRequest::Admission, true);
    let sharded_settlement = platform_write_queues(PlatformWriteRequest::Settlement, true);
    let period_settlement = platform_write_queues(PlatformWriteRequest::Settlement, false);
    let ordinary = vec![PlatformTurnLog::Other];
    let no_turn = platform_write_queues(PlatformWriteRequest::Conversation(ordinary.as_slice()), false);
    assert(!sharded_settlement); // checks platform_write_queues_rule as platform_write_queues with check_platform_write_queues in platform_write::only_admission_waits_for_the_period_queue_when_sharded
    assert(admission && period_settlement && !no_turn);
}

}
