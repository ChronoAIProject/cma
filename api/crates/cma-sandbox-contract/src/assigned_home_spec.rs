use cma_runtime_wire::agent_sandbox::model::dns_label_rule;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn assigned_sandbox_rule(name: Option<&str>, assigned: Option<&str>) -> bool {
    match name {
        None => assigned is None,
        Some(name) => if dns_label_rule(encode_utf8(name@)) { assigned == Some(name) } else { assigned is None },
    }
}

}
