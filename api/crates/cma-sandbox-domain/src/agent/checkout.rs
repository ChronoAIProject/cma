//! What a failed Worktree checkout says about its outcome.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkout_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const REJECTED: &str = "agent_runtime_rejected";

// Rule — A checkout is retained when the runtime rejected the call and its detail starts with exactly that code.
#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures retained_checkout_rule(class, detail, retained)))]
pub fn checkout_is_retained(class: &str, detail: &str) -> bool {
    let text = detail.as_bytes();
    let code = "agent_worktree_checkout_retained: ".as_bytes();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(REJECTED@ == "agent_runtime_rejected"@);
        assert(code@.is_prefix_of(text@) <==> starts_with_code(detail, "agent_worktree_checkout_retained: "));
    }
    class == REJECTED && text.starts_with(code)
}

// Rule — The outcome of a checkout is open when the runtime rejected the call and its detail names a retained checkout or an unknown result.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures open_checkout_rule(class, detail, open)))]
pub fn checkout_outcome_is_open(class: &str, detail: &str) -> bool {
    let text = detail.as_bytes();
    let code = "runtime_mutation_outcome_unknown: ".as_bytes();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(REJECTED@ == "agent_runtime_rejected"@);
        assert(code@.is_prefix_of(text@) <==> starts_with_code(detail, "runtime_mutation_outcome_unknown: "));
    }
    class == REJECTED && text.starts_with(code) || checkout_is_retained(class, detail)
}
