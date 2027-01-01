use crate::task_experience::selection::listed_once_rule;
use cma_types::resource_access::has_non_whitespace;

verus! {

pub open spec fn proposal_key_byte(byte: u8) -> bool {
    (65 <= byte <= 90) || (97 <= byte <= 122) || (48 <= byte <= 57) || byte == 45 || byte == 95 || byte == 46 || byte == 58
}

pub open spec fn proposal_key_rule(key: Seq<char>, valid: bool) -> bool {
    let bytes = vstd::utf8::encode_utf8(key);
    valid == (1 <= bytes.len() <= 128
        && forall|i: int| 0 <= i < bytes.len() ==> proposal_key_byte(#[trigger] bytes[i]))
}

pub open spec fn lowercase_digit(byte: u8) -> bool {
    (48 <= byte <= 57) || (97 <= byte <= 102)
}

pub open spec fn retry_identifier_rule(id: Seq<char>, valid: bool) -> bool {
    let bytes = vstd::utf8::encode_utf8(id);
    valid == (bytes.len() == 68 && bytes[0] == 97 && bytes[1] == 97 && bytes[2] == 114 && bytes[3] == 95
        && forall|i: int| 4 <= i < 68 ==> lowercase_digit(#[trigger] bytes[i]))
}

pub open spec fn refused_in_reason(scalar: char) -> bool {
    ((scalar as u32) < 32 && scalar != '\n' && scalar != '\t') || 127 <= (scalar as u32) < 160
}

pub open spec fn proposal_reason_rule(reason: Seq<char>, valid: bool) -> bool {
    valid == (has_non_whitespace(reason)
        && vstd::utf8::encode_utf8(reason).len() <= 2048
        && forall|i: int| 0 <= i < reason.len() ==> !refused_in_reason(#[trigger] reason[i]))
}

pub open spec fn access_proposal_rule(proposal: AgentAccessProposal, valid: bool) -> bool {
    valid == (crate::access_service_selection_valid(proposal.services@)
        && listed_once_rule(proposal.services@, true)
        && proposal_key_rule(proposal.request_key@, true)
        && (proposal.retry_of is Some ==> retry_identifier_rule(proposal.retry_of->0@, true))
        && proposal_reason_rule(proposal.reason@, true))
}

} // verus!
