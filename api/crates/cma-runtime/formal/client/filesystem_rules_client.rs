use cma_runtime::filesystem_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_observed_relative_path(original: &str, converted: Option<&str>, parts: &[PathPart<'_>]) {
    let allowed = observed_relative_path_allowed(original, converted, parts);
    assert(allowed ==> (forall|i: int| 0 <= i < parts@.len() ==> (#[trigger] parts@[i]) is Normal)); // checks observed_relative_path_rule with filesystem_rules_client::check_observed_relative_path in filesystem_rules::relative_filesystem_path_requires_only_normal_components_and_exact_text
    assert(allowed ==> converted is Some && converted->Some_0@ == original@);
    let missing = observed_relative_path_allowed("good", None, &[]);
    assert(!missing);
}

}
