use crate::agent_sandbox::model::dns_label_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn pod_uid_rule(bytes: Seq<u8>) -> bool {
    dns_label_rule(bytes)
}

}
