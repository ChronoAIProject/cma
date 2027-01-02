use crate::{byte_sink::digest_matches_rule, provider_finality::provider_finality_digest_rule};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn open_agent_plan_admission_result(
    operation: &str, digests: Option<(&str, &str)>, directory: &str, expected: &str,
    action: OpenAgentPlanAdmission,
) -> bool {
    let key = provider_finality_digest_rule(operation.spec_bytes());
    let matches = digests matches Some((stored, computed))
        && digest_matches_rule(stored@, computed@) && directory@ == expected@;
    &&& (action is ReadDigest <==> key && digests is None)
    &&& (action is Render <==> key && matches)
    &&& (action is Refuse <==> !key || (digests is Some && !matches))
}

}
