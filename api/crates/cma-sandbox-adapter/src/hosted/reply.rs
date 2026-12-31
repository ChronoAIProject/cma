use super::exchange_policy::exchange_reply_matches;
use super::hosted_exchange::received_operation;
use cma_runtime_wire::wire::{ResponseFrame, WireOperation};

struct ReceivedControlOperation(Option<WireOperation>);

impl PartialEq<WireOperation> for ReceivedControlOperation {
    // formal: core — Compare the actual projected and expected operations. | hosted::exchange_policy::exchange_reply_matches
    fn eq(&self, expected: &WireOperation) -> bool {
        exchange_reply_matches(*expected, self.0)
    }
}

// formal: no decision — Wrap the original operation projection.
pub fn response_operation(response: &ResponseFrame) -> impl PartialEq<WireOperation> {
    ReceivedControlOperation(received_operation(response))
}
