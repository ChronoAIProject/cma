use cma_sandbox_domain::agent_work::retained_skill::{
    valid_retained_skill_material, valid_retained_skill_text,
};
use cma_sandbox_domain::agent_work::ResolvedAgentSkill;
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_retained_skill_text() {
    let accepted = valid_retained_skill_text("v");
    let leading_space = valid_retained_skill_text(" v");
    let trailing_space = valid_retained_skill_text("v ");
    proof {
        reveal_strlit("v");
        reveal_strlit(" v");
        reveal_strlit("v ");
        vstd::string::is_ascii_spec_bytes("v");
        assert(encode_utf8("v"@) =~= seq![118u8]);
        assert(" v"@[0].is_whitespace());
        assert("v "@.last().is_whitespace());
    }
    assert(accepted && !leading_space && !trailing_space); // checks retained_skill_text_rule with retained_skill_client::check_retained_skill_text in retained_skill::retained_archive_preserves_text_and_digest_boundaries
}

pub fn check_retained_skill_material(archive: &ResolvedAgentSkill)
    requires
        encode_utf8(archive.archive_sha256@).len() == 64,
        encode_utf8(archive.archive_sha256@)[0] == 65,
{
    let valid = valid_retained_skill_material(archive);
    assert(!valid); // checks retained_skill_material_rule with retained_skill_client::check_retained_skill_material in retained_skill::retained_archive_preserves_text_and_digest_boundaries
}

}
