use cma_runtime_wire::agent_sandbox::model::dns_label_rule;
use vstd::string::StringSliceAdditionalSpecFns;

use crate::runtime_startup_policy::image_matching::image_bytes_match_at_rule;

verus! {

pub open spec fn provider_handle_matches_rule(handle: &str, name: &str, uid: &str) -> bool {
    let bytes = handle.spec_bytes();
    let prefix = seq![97u8, 103, 101, 110, 116, 45, 115, 97, 110, 100, 98, 111, 120, 58];
    let separator = prefix.len() + name.spec_bytes().len();
    ||| handle@ == name@
    ||| {
        &&& dns_label_rule(name.spec_bytes())
        &&& dns_label_rule(uid.spec_bytes())
        &&& bytes.len() == separator + 1 + uid.spec_bytes().len()
        &&& image_bytes_match_at_rule(bytes, 0, prefix)
        &&& image_bytes_match_at_rule(bytes, prefix.len() as int, name.spec_bytes())
        &&& bytes[separator as int] == 58u8
        &&& image_bytes_match_at_rule(bytes, (separator + 1) as int, uid.spec_bytes())
    }
}

}
