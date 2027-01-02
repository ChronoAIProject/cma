use vstd::string::StringSliceAdditionalSpecFns;

pub use self::status_rules::{StatusEvidence, StatusRefusal, project_evidence, ready_identity, refusal_message, validate_observation};

verus! {

pub open spec fn home_identity_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45 || byte == 95
}

pub open spec fn home_identity_rule(bytes: Seq<u8>) -> bool {
    bytes.len() == 43 && forall |i: int| 0 <= i < bytes.len() ==> home_identity_byte(#[trigger] bytes[i])
}

pub open spec fn runtime_status_request_rule(
    sandbox_id: Seq<char>,
    generation: u64,
    home_identity: Seq<u8>,
    result: std::result::Result<(), &'static str>,
) -> bool {
    let valid = generation != 0
        && crate::bounded_text::bounded_text_rule(sandbox_id, 256, true)
        && home_identity_rule(home_identity);
    match result {
        Ok(()) => valid,
        Err(message) => !valid && message@ == "runtime status identity is invalid"@,
    }
}

}
