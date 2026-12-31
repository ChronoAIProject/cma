use vstd::string::StringSliceAdditionalSpecFns;

use crate::title_effect_intent::title_holder_rule;

verus! {

pub open spec fn cancellation_control(character: char) -> bool {
    let code = character as u32;
    code < 0x20 || 0x7f <= code <= 0x9f
}

pub open spec fn cancellation_identity_rule(id: &str, valid: bool) -> bool {
    valid <==> title_holder_rule(id, true)
        && forall |i: int| 0 <= i < id@.len() ==> !cancellation_control(#[trigger] id@[i])
}

pub open spec fn cancellation_revision_rule(revision: u64, valid: bool) -> bool {
    valid <==> 0 < revision < 0x8000_0000_0000_0000
}

pub open spec fn cancellation_record_rule(record: CancellationRecord, valid: bool) -> bool {
    let of_another = record.own_command && record.other_target && record.same_request;
    valid <==> record.interrupt && record.completed_unstarted && !record.has_output && of_another && record.dated
        && record.version == 1
}

pub open spec fn cancelled_response_rule(
    same_command: bool, same_response: bool, same_scope: bool, message: bool, valid: bool,
) -> bool {
    !valid <==> !same_command || !same_response || !same_scope || !message
}

}
