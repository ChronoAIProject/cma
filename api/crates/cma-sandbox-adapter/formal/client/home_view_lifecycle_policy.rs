use cma_sandbox_adapter::home_view_lifecycle_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_home_view_source_check(prior: Option<&str>, observed: Option<&str>) {
    let check = home_view_source_check(prior, observed);
    let ghost same = prior is Some && observed is Some && prior->Some_0@ == observed->Some_0@;
    assert((check is ConfirmSource) == (prior is None) // checks home_view_source_check_rule with check_home_view_source_check in restored_view_rechecks_until_the_original_binding
        && ((check is SameBinding) == same)
        && ((check is ChangedBinding) == (prior is Some && !same)));
    proof { reveal_strlit("first"); reveal_strlit("other"); }
    let initial = home_view_source_check(None, Some("first"));
    let same = home_view_source_check(Some("first"), Some("first"));
    let disappeared = home_view_source_check(Some("first"), None);
    let replaced = home_view_source_check(Some("first"), Some("other"));
    assert(initial is ConfirmSource && same is SameBinding
        && disappeared is ChangedBinding && replaced is ChangedBinding);
}

}
