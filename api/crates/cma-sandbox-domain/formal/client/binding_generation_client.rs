use cma_sandbox_domain::binding::retained_authority::BindingGenerationGuard;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_binding_generation_guard(guard: &BindingGenerationGuard, generation: u64) {
    let accepted = guard.valid(generation);
    assert(accepted ==> guard.generation == generation); // checks binding_generation_guard_rule with binding_generation_client::check_binding_generation_guard in binding_generation::binding_generation_requires_an_exact_preparation_identity
    let preparation_id = "bprep_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let retained = BindingGenerationGuard { generation: 0, operation_id: preparation_id.to_owned() };
    let valid = retained.valid(0);
    let next = retained.valid(1);
    let short = BindingGenerationGuard { generation: 1, operation_id: "bprep_".to_owned() };
    let truncated = short.valid(1);
    proof {
        reveal_strlit("bprep_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef");
        reveal_strlit("bprep_");
        vstd::string::is_ascii_spec_bytes(preparation_id);
        vstd::string::is_ascii_spec_bytes("bprep_");
        assert(preparation_id.spec_bytes().len() == 70);
        assert forall|i: int| 6 <= i < 70 implies
            (48 <= #[trigger] preparation_id.spec_bytes()[i] <= 57 || 97 <= preparation_id.spec_bytes()[i] <= 102) by {
            assert(6 <= i < 70);
        }
    }
    assert(valid && !next && !truncated);
}

}
