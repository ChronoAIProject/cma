use crate::binding::validation::binding_digest_byte;
use cma_types::resource_access::has_non_whitespace;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn approval_id_scalar(scalar: char) -> bool {
    32 <= scalar as u32 <= 126 || 160 <= scalar as u32
}

pub open spec fn operation_approval_id_spelling(id: Seq<char>) -> bool {
    has_non_whitespace(id) && encode_utf8(id).len() <= 512
        && forall|index: int| 0 <= index < id.len() ==> approval_id_scalar(#[trigger] id[index])
}

pub open spec fn operation_approval_id_rule(id: &str, valid: bool) -> bool {
    valid == operation_approval_id_spelling(id@)
}

pub open spec fn operation_approval_admission_rule<Decision>(
    id: Seq<char>, decision: Decision, result: &Result<(String, Decision), SandboxModelError>,
) -> bool {
    match result {
        Ok((retained, selected)) => operation_approval_id_spelling(id)
            && retained@ == id && *selected == decision,
        Err(SandboxModelError::InvalidValue { field }) =>
            !operation_approval_id_spelling(id) && field@ == "agent.operation.intent"@,
        _ => false,
    }
}

pub open spec fn operation_digest_shape(digest: &str, valid: bool) -> bool {
    let bytes = encode_utf8(digest@);
    valid == (bytes.len() == 64
        && forall|i: int| 0 <= i < bytes.len() ==> binding_digest_byte(#[trigger] bytes[i]))
}

}
