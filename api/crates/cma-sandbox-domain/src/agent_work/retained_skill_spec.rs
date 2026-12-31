use crate::binding::validation::binding_digest_byte;
use crate::turn_timeout::approval_checks::timeout_identifier_scalar;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn retained_skill_text(text: Seq<char>) -> bool {
    &&& 0 < text.len()
    &&& encode_utf8(text).len() <= 256
    &&& !text[0].is_whitespace()
    &&& !text.last().is_whitespace()
    &&& forall|i: int| 0 <= i < text.len() ==> timeout_identifier_scalar(#[trigger] text[i])
}

pub open spec fn retained_skill_text_rule(text: &str, valid: bool) -> bool {
    valid == retained_skill_text(text@)
}

pub open spec fn retained_skill_material_rule(skill: &ResolvedAgentSkill, valid: bool) -> bool {
    let name_valid = match &skill.name {
        None => true,
        Some(name) => retained_skill_text(name@),
    };
    let digest = encode_utf8(skill.archive_sha256@);
    valid == (0 < encode_utf8(skill.id.0@).len() <= 256
        && name_valid
        && retained_skill_text(skill.version@)
        && digest.len() == 64
        && forall|i: int| 0 <= i < digest.len() ==> binding_digest_byte(#[trigger] digest[i]))
}

}
