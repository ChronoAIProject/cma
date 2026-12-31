use crate::{
    rules::lower_hex_rule,
    workspace_worker_store::scoped_evidence::lease_choice::removal_prefix_matches,
};

verus! {

pub open spec fn recovery_carrier_key_rule(key: Seq<u8>, allowed: bool) -> bool {
    let prefix = b"capacity-recovery:"@;
    allowed == (removal_prefix_matches(key, prefix) && lower_hex_rule(key.skip(prefix.len() as int), true))
}

}
