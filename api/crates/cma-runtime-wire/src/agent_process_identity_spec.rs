pub use decimal::{decimal_bytes_value, decimal_chars_value, decimal_text, parse_decimal, parse_process_id, unsigned_decimal_representation, unsigned_decimal_text_rule};
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {
pub open spec fn action_text(action: AgentProcessAction) -> Seq<char> {
    if action is Open { "open"@ } else { "close"@ }
}

pub open spec fn process_prefix_rule(action: AgentProcessAction, slot: &str, text: Seq<char>) -> bool {
    text =~= process_prefix_text(action, slot)
}

pub open spec fn process_prefix_text(action: AgentProcessAction, slot: &str) -> Seq<char> {
    "agent:"@ + slot@ + ":"@ + action_text(action) + ":"@
}

pub open spec fn process_operation_id_rule(action: AgentProcessAction, slot: &str, incarnation: u64, text: Seq<char>) -> bool {
    let prefix = process_prefix_text(action, slot);
    if incarnation == 1 {
        text =~= prefix + "v1"@
    } else {
        text =~= prefix + decimal::unsigned_decimal_representation(incarnation) + ":v1"@
    }
}

pub open spec fn process_incarnation_rule(action: AgentProcessAction, slot: &str, operation: &str) -> Option<u64> {
    decimal::parse_process_id_rule(encode_utf8(process_prefix_text(action, slot)), operation.spec_bytes())
}
}
