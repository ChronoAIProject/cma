use cma_sandbox_adapter::{codex_home_identity::codex_digest_byte, codex_home_plan::*};
use vstd::prelude::*;

verus! {

pub fn check_skill_claim() {
    let good = [b'f'; 64];
    let short = [b'0'; 63];
    let valid = codex_skill_claim(&good, "archive");
    let bad_digest = codex_skill_claim(&short, "archive");
    let missing = codex_skill_claim(&good, "");
    proof {
        reveal_strlit("archive");
        reveal_strlit("");
        assert("archive"@.len() != 0 && ""@.len() == 0);
        assert(good@ =~= Seq::new(64, |_i: int| b'f'));
        assert(forall |i: int| 0 <= i < good@.len() ==> codex_digest_byte(#[trigger] good@[i]));
        assert(short@.len() == 63);
    }
    assert(valid && !bad_digest && !missing); // checks codex_skill_claim_rule with codex_home_plan::check_skill_claim in codex_home_plan_boundaries
}

pub fn check_skill_name() {
    let printable_bytes = [0xc3, 0x9f];
    let control_bytes = [b'a', 0xc2, 0x9f];
    let boundary = [b'a'; 256];
    let excessive = [b'a'; 257];
    let printable = codex_skill_name(&printable_bytes, 2);
    let control = codex_skill_name(&control_bytes, 3);
    let exact = codex_skill_name(&boundary, boundary.len());
    let large = codex_skill_name(&excessive, excessive.len());
    let trimmed = codex_skill_name(&printable_bytes, 1);
    proof {
        assert(boundary@ =~= Seq::new(256, |_i: int| b'a'));
        assert(excessive@.len() == 257);
        assert(forall |i: int| 0 <= i < boundary@.len() ==> !#[trigger] codex_control_at(boundary@, i));
        assert forall |i: int| 0 <= i < printable_bytes@.len() implies !#[trigger] codex_control_at(printable_bytes@, i) by {
            if i == 0 { assert(printable_bytes@[i] == 0xc3); }
            else { assert(i == 1 && printable_bytes@[i] == 0x9f); }
        };
        assert(codex_control_at(control_bytes@, 1));
    }
    assert(printable && !control && exact && !large && !trimmed); // checks codex_skill_name_rule with codex_home_plan::check_skill_name in codex_home_plan_boundaries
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
