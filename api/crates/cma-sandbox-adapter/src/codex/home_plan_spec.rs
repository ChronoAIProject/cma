verus! {

pub open spec fn codex_skill_claim_rule(digest: &[u8], source: &str, result: bool) -> bool {
    result <==> super::home_identity::codex_skill_digest_rule(digest, true) && source@.len() > 0
}

pub open spec fn codex_control_at(bytes: Seq<u8>, index: int) -> bool {
    bytes[index] < 32 || bytes[index] == 127 || (bytes[index] == 194
        && index + 1 < bytes.len() && 128 <= bytes[index + 1] < 160)
}

pub open spec fn codex_skill_name_rule(bytes: Seq<u8>, trimmed_length: usize, result: bool) -> bool {
    result <==> (0 < bytes.len() <= 256 && bytes.len() == trimmed_length
        && (forall |i: int| 0 <= i < bytes.len() ==> !#[trigger] codex_control_at(bytes, i)))
}

pub open spec fn codex_fallback_link_rule(id_present: bool, name_present: bool, result: bool) -> bool {
    !result <==> id_present || name_present
}

pub open spec fn codex_launch_plan_rule(isolated: bool, own_credential: bool, result: Option<CodexLaunchPlan>) -> bool {
    match result {
        Some(CodexLaunchPlan::IsolatedManaged) => isolated && !own_credential,
        Some(CodexLaunchPlan::SharedManaged) => !isolated && !own_credential,
        Some(CodexLaunchPlan::SharedCredential) => !isolated && own_credential,
        None => isolated && own_credential,
    }
}

}
