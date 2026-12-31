use crate::turn_timeout::approval_checks::timeout_identifier_scalar;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn live_skill_id_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122
        || byte == 45 || byte == 95 || byte == 46
}

pub open spec fn live_skill_id_rule(id: &str, valid: bool) -> bool {
    let bytes = id.spec_bytes();
    valid == (0 < bytes.len() <= 64 && bytes[0] != 46
        && id@ != "nyxid"@ && id@ != "ornn-agent-manual-cli"@
        && forall|i: int| 0 <= i < bytes.len() ==> live_skill_id_byte(#[trigger] bytes[i]))
}

pub open spec fn live_skill_version_rule(version: Option<&str>, valid: bool) -> bool {
    valid == match version {
        None => false,
        Some(version) => {
            let text = version@;
            &&& 0 < text.len()
            &&& text[0] != '@'
            &&& !text[0].is_whitespace()
            &&& !text.last().is_whitespace()
            &&& version.spec_bytes().len() <= 256
            &&& forall|i: int| 0 <= i < text.len() ==> timeout_identifier_scalar(#[trigger] text[i])
        },
    }
}

pub open spec fn live_skill_reference_rule(id: &str, version: Option<&str>, valid: bool) -> bool {
    valid == (live_skill_id_rule(id, true) && live_skill_version_rule(version, true))
}

}
