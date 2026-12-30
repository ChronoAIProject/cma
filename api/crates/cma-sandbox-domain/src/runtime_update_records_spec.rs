use cma_types::resource_access::{has_control, has_non_whitespace};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn retained_runtime_version_rule(value: &str, valid: bool) -> bool {
    valid <==> (value.spec_bytes().len() <= 512
        && has_non_whitespace(value@) && !has_control(value@))
}

}
