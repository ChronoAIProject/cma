use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn starts_with_code(detail: &str, code: &str) -> bool {
    code.spec_bytes().len() <= detail.spec_bytes().len()
        && detail.spec_bytes().take(code.spec_bytes().len() as int) == code.spec_bytes()
}

pub open spec fn retained_checkout_rule(class: &str, detail: &str, retained: bool) -> bool {
    retained <==> class@ == "agent_runtime_rejected"@ && starts_with_code(detail, "agent_worktree_checkout_retained: ")
}

pub open spec fn open_checkout_rule(class: &str, detail: &str, open: bool) -> bool {
    open <==> class@ == "agent_runtime_rejected"@ && (starts_with_code(detail, "runtime_mutation_outcome_unknown: ")
        || starts_with_code(detail, "agent_worktree_checkout_retained: "))
}

} // verus!
