use cma_operation_runner::fenced_timeout::start_agent_memory::*;
use cma_operation_runner::ownership::OwnerIdentity;
use vstd::prelude::*;

verus! {

pub fn check_memory_startup_receiver_order() {
    proof { reveal_strlit("agent"); reveal_strlit("foreign"); reveal_strlit("member"); }
    let owner = OwnerIdentity { agent_id: "agent", instance_id: "member", protocol: 3, epoch: 7 };
    let unowned = memory_startup_receiver("agent", "member", 3, None, None);
    let unread = memory_startup_receiver("agent", "member", 3, Some(owner), None);
    let exact = memory_startup_receiver("agent", "member", 3, Some(owner), Some(true));
    let expired = memory_startup_receiver("agent", "member", 3, Some(owner), Some(false));
    let other = memory_startup_receiver("foreign", "member", 3, Some(owner), None);
    let other_member = memory_startup_receiver("agent", "foreign", 3, Some(owner), None);
    let other_protocol = memory_startup_receiver("agent", "member", 4, Some(owner), None);
    let zero = memory_startup_receiver("agent", "member", 3, Some(OwnerIdentity { epoch: 0, ..owner }), None);
    assert(unowned is Unowned && unread is ReadCurrent && expired is Refuse && other is Refuse
        && other_member is Refuse && other_protocol is Refuse && zero is Refuse);
    assert(exact == MemoryStartupReceiver::Current(7)); // checks memory_startup_receiver_result with start_agent_memory_order_client::check_memory_startup_receiver_order in start_agent_memory::memory_startup_samples_liveness_only_for_the_exact_receiver
}

pub fn check_memory_ready_read_order() {
    let parents = memory_ready_read_step(true, None, Some(true), Some(true), Some(true));
    let logs = memory_ready_read_step(true, Some(true), None, Some(true), Some(true));
    let event = memory_ready_read_step(true, Some(true), Some(true), None, Some(true));
    let command = memory_ready_read_step(true, Some(true), Some(true), Some(true), None);
    let denied = memory_ready_read_step(true, Some(false), Some(true), Some(true), Some(true));
    let wrong = memory_ready_read_step(false, Some(true), Some(true), Some(true), Some(true));
    let accepted = memory_ready_read_step(true, Some(true), Some(true), Some(true), Some(true));
    assert(parents is Parents && event is Event && command is Command);
    assert(denied == MemoryReadyReadStep::Answer(false) && wrong == MemoryReadyReadStep::Answer(false));
    assert(logs is Logs && accepted == MemoryReadyReadStep::Answer(true)); // checks memory_ready_read_step_result with start_agent_memory_order_client::check_memory_ready_read_order in start_agent_memory::memory_ready_checks_parents_logs_event_and_optional_command_in_order
}

}
