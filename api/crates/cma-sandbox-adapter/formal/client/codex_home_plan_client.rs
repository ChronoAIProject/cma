use cma_sandbox_adapter::{codex_home_identity::codex_digest_byte, codex_home_plan::*};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::{is_ascii_chars, is_ascii_chars_encode_utf8};

verus! {

pub fn check_skill_claim(digest: &[u8], source: &str) {
    let actual = codex_skill_claim(digest, source);
    let ghost malformed = digest@.len() != 64
        || (exists |i: int| 0 <= i < digest@.len()
            && !(48 <= #[trigger] digest@[i] <= 57 || 65 <= digest@[i] <= 70 || 97 <= digest@[i] <= 102))
        || (forall |i: int| 0 <= i < source@.len() ==> (#[trigger] source@[i]).is_whitespace());
    assert(!actual == malformed); // checks codex_skill_claim_rule with codex_home_plan::check_skill_claim in codex_home_plan_boundaries

    let good = [b'f'; 64];
    let valid = codex_skill_claim(&good, "a");
    let blank = codex_skill_claim(&good, " ");
    proof {
        reveal_strlit("a");
        reveal_strlit(" ");
        assert("a"@ =~= seq!['a'] && " "@ =~= seq![' ']);
        assert(!'a'.is_whitespace() && ' '.is_whitespace()) by (compute);
        assert(exists |i: int| 0 <= i < "a"@.len() && !(#[trigger] "a"@[i]).is_whitespace()) by {
            assert("a"@[0] == 'a');
        };
        assert forall |i: int| 0 <= i < " "@.len() implies (#[trigger] " "@[i]).is_whitespace() by {
            assert(i == 0);
        };
        assert(good@ =~= Seq::new(64, |_i: int| b'f'));
        assert(forall |i: int| 0 <= i < good@.len() ==> codex_digest_byte(#[trigger] good@[i]));
    }
    assert(valid && !blank);
}

pub fn check_skill_name(name: &str) {
    let actual = codex_skill_name(name);
    let ghost malformed = name.spec_bytes().len() == 0 || name.spec_bytes().len() > 256
        || (name@.len() > 0 && (name@[0].is_whitespace() || name@[name@.len() - 1].is_whitespace()))
        || (exists |i: int| 0 <= i < name@.len() && {
            let scalar = (#[trigger] name@[i]) as u32;
            scalar < 32 || 127 <= scalar < 160
        });
    assert(!actual == malformed); // checks codex_skill_name_rule with codex_home_plan::check_skill_name in codex_home_plan_boundaries

    let normal = codex_skill_name("a");
    let padded = codex_skill_name("a ");
    proof {
        reveal_strlit("a");
        reveal_strlit("a ");
        assert("a"@ =~= seq!['a']);
        assert("a "@ =~= seq!['a', ' ']);
        assert(is_ascii_chars("a"@) && is_ascii_chars("a "@));
        is_ascii_chars_encode_utf8("a"@);
        is_ascii_chars_encode_utf8("a "@);
        assert("a".spec_bytes() =~= seq![97u8] && "a ".spec_bytes() =~= seq![97u8, 32u8]);
        assert(!'a'.is_whitespace() && ' '.is_whitespace()) by (compute);
    }
    assert(normal && !padded);
}

pub fn check_fallback(id_present: bool, name_present: bool) {
    let actual = codex_fallback_link(id_present, name_present);
    let unclaimed = codex_fallback_link(false, false);
    let has_id = codex_fallback_link(true, false);
    let has_name = codex_fallback_link(false, true);
    assert((actual ==> !id_present && !name_present) && unclaimed && !has_id && !has_name); // checks codex_fallback_link_rule with codex_home_plan::check_fallback in codex_home_plan_boundaries
}

pub fn check_launch_plan() {
    let isolated = codex_launch_plan(true, false);
    let managed = codex_launch_plan(false, false);
    let shared = codex_launch_plan(false, true);
    let refused = codex_launch_plan(true, true);
    let ghost routed = match (isolated, managed, shared) {
        (Some(CodexLaunchPlan::IsolatedManaged), Some(CodexLaunchPlan::SharedManaged), Some(CodexLaunchPlan::SharedCredential)) => true,
        _ => false,
    };
    assert(routed && refused is None); // checks codex_launch_plan_rule with codex_home_plan::check_launch_plan in codex_home_plan_boundaries
}

}
