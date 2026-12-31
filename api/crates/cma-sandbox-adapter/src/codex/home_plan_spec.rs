use cma_runtime_wire::provider_finality::provider_finality_identifier_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn codex_skill_source_prefix(text: Seq<char>, remaining: Seq<char>) -> bool {
    let consumed = text.len() - remaining.len();
    &&& 0 <= consumed <= text.len()
    &&& remaining =~= text.skip(consumed)
    &&& forall |index: int| 0 <= index < consumed ==> (#[trigger] text[index]).is_whitespace()
}

pub open spec fn codex_skill_claim_rule(digest: &[u8], source: &str, result: bool) -> bool {
    result <==> (super::home_identity::codex_skill_digest_rule(digest, true)
        && exists |index: int| 0 <= index < source@.len() && !(#[trigger] source@[index]).is_whitespace())
}

pub open spec fn codex_skill_name_rule(name: &str, result: bool) -> bool {
    result <==> (name.spec_bytes().len() <= 256 && provider_finality_identifier_rule(name@))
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
