use crate::scheduling::scheduler_edge_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn association_identity_rule(
    observed: Option<&str>, first: &str, second: &str, result: bool,
) -> bool {
    result <==> match observed {
        Some(value) => set![first@, second@].contains(value@),
        None => false,
    }
}

pub open spec fn association_digest_rule(label: &[u8], prefix: &str, result: bool) -> bool {
    result <==> label@.len() == prefix.spec_bytes().len()
        && matches_edge_prefix(label@, prefix.spec_bytes())
}

pub open spec fn matches_edge_prefix(name: Seq<u8>, prefix: Seq<u8>) -> bool {
    scheduler_edge_rule(name, prefix, Edge::Start)
}

pub open spec fn association_name_rule(
    name: &[u8], pool: &[u8], prefix: &[u8], result: bool,
) -> bool {
    let boundary = prefix.len() as int + pool.len() as int;
    result <==> {
        &&& boundary < name.len()
        &&& matches_edge_prefix(name@, prefix@)
        &&& name@[boundary] == b'-'
        &&& forall |i: int| 0 <= i < pool.len() ==> #[trigger] name@[prefix.len() as int + i] == pool@[i]
    }
}

}
