use cma_runtime_wire::open_agent_plan::{open_agent_plan_admission, OpenAgentPlanAdmission};
use cma_runtime_wire::provider_finality::provider_finality_digest_rule;
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn check_open_agent_plan(
    operation: &str, digests: Option<(&str, &str)>, actual: &str, expected: &str,
) {
    let decision = open_agent_plan_admission(operation, digests, actual, expected);
    let ghost bytes = operation.spec_bytes();
    let ghost canonical = bytes.len() == 64
        && forall |i: int| 0 <= i < bytes.len() ==> {
            let b = #[trigger] bytes[i];
            (48 <= b <= 57) || (97 <= b <= 102)
        };
    assert(canonical == provider_finality_digest_rule(bytes));
    let ghost exact = digests matches Some((stored, computed))
        && stored@ == computed@ && actual@ == expected@;
    assert((decision == OpenAgentPlanAdmission::ReadDigest) == (canonical && digests is None));
    assert((decision == OpenAgentPlanAdmission::Render) == (canonical && exact)); // checks open_agent_plan_admission_result with open_agent_plan_client::check_open_agent_plan in open_agent_plan::open_plan_reads_the_digest_only_for_canonical_keys_and_checks_the_original_path
    assert((decision == OpenAgentPlanAdmission::Refuse) == (!canonical || (digests is Some && !exact)));
}

}
