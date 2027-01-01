//! Determine when the existing process-local platform writer lock is needed.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("platform_write_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PlatformTurnLog {
    Started,
    Terminal,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(queues => ensures platform_turn_queues_rule(logs, sharded, queues)))]
pub fn platform_turn_queues(logs: &[PlatformTurnLog], sharded: bool) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= logs.len(),
            forall|previous: int| 0 <= previous < index as int ==>
                !platform_log_queues(#[trigger] logs@[previous], sharded),
        decreases logs.len() - index,
    ))]
    while index < logs.len() {
        match logs[index] {
            PlatformTurnLog::Started => {
                #[cfg(verus_keep_ghost)]
                vstd::prelude::proof! {
                    assert(platform_log_queues(logs@[index as int], sharded));
                }
                return true;
            }
            PlatformTurnLog::Terminal if !sharded => {
                #[cfg(verus_keep_ghost)]
                vstd::prelude::proof! {
                    assert(platform_log_queues(logs@[index as int], sharded));
                }
                return true;
            }
            _ => {}
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PlatformWriteRequest<'a> {
    Admission,
    Settlement,
    Conversation(&'a [PlatformTurnLog]),
}

#[cfg_attr(verus_keep_ghost, verus_spec(queues => ensures platform_write_queues_rule(request, sharded, queues)))]
pub fn platform_write_queues(request: PlatformWriteRequest<'_>, sharded: bool) -> bool {
    match request {
        PlatformWriteRequest::Admission => true,
        PlatformWriteRequest::Settlement => !sharded,
        PlatformWriteRequest::Conversation(logs) => platform_turn_queues(logs, sharded),
    }
}
