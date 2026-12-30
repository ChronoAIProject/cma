verus! {

broadcast use {routing_proofs::prefix_and_length_mean_equal, routing_proofs::slash_bounded_prefix};

mod routing_proofs {
    use super::*;

pub broadcast proof fn prefix_and_length_mean_equal(path: Seq<u8>, prefix: Seq<u8>)
    ensures (path.len() == prefix.len() && #[trigger] crate::rules::is_prefix(path, prefix)) <==> path == prefix,
{
    if path.len() == prefix.len() && crate::rules::is_prefix(path, prefix) {
        assert(path =~= prefix);
    }
}

pub broadcast proof fn slash_bounded_prefix(path: Seq<u8>, prefix: Seq<u8>)
    ensures #[trigger] crate::rules::is_prefix(path, prefix + seq![b'/']) <==>
        (path.len() > prefix.len() && crate::rules::is_prefix(path, prefix) && path[prefix.len() as int] == b'/'),
{
    let bounded = prefix + seq![b'/'];
    assert(bounded.len() == prefix.len() + 1);
    assert(bounded[prefix.len() as int] == b'/');
    if crate::rules::is_prefix(path, bounded) {
        assert forall|index: int| 0 <= index < prefix.len() implies
            #[trigger] path[index] == prefix[index] by {
            assert(path[index] == bounded[index]);
        };
        assert(path[prefix.len() as int] == bounded[prefix.len() as int]);
    } else if path.len() > prefix.len()
        && crate::rules::is_prefix(path, prefix)
        && path[prefix.len() as int] == b'/'
    {
        assert forall|index: int| 0 <= index < bounded.len() implies
            #[trigger] path[index] == bounded[index] by {
            if index < prefix.len() {
                assert(path[index] == prefix[index]);
            }
        };
    }
}

} // mod routing_proofs

pub open spec fn deliverable_home_offset_result(
    path: Seq<u8>,
    sandbox_home: Seq<u8>,
    result: Option<usize>,
) -> bool {
    let home = crate::rules::is_prefix(path, sandbox_home)
        && crate::rules::is_prefix(path, [b'/', b'h', b'o', b'm', b'e', b'/']@);
    result == if home { Some(6) } else { None }
}

pub open spec fn home_slash_tail(home: Seq<u8>, from: int) -> bool {
    forall|i: int| from <= i < home.len() ==> #[trigger] home[i] == b'/'
}

pub open spec fn deliverable_path_route_result(
    path: Seq<u8>,
    sandbox_home: Seq<u8>,
    route: DeliverablePathRoute,
) -> bool {
    let trimmed_root = crate::rules::is_prefix(sandbox_home, path)
        && home_slash_tail(sandbox_home, path.len() as int)
        && (path.len() == 0 || path.last() != b'/');
    let is_root = path.len() == 0 || path == [b'.']@ || path == [b'.', b'/']@
        || path == sandbox_home || trimmed_root;
    let home_relative = crate::rules::is_prefix(path, sandbox_home)
        && crate::rules::is_prefix(path, [b'/', b'h', b'o', b'm', b'e', b'/']@);
    let dot_relative = crate::rules::is_prefix(path, [b'.', b'/']@);
    match route {
        DeliverablePathRoute::RefuseRoot => is_root,
        DeliverablePathRoute::HomeRelative(offset) => !is_root && home_relative && offset == 6,
        DeliverablePathRoute::Relative(offset) => !is_root && !home_relative
            && offset == if dot_relative { 2usize } else { 0usize },
    }
}

pub open spec fn deliverable_fallback_result(
    relative: Seq<u8>,
    prefix: Option<&[u8]>,
    first_not_found: bool,
    result: bool,
) -> bool {
    result == match prefix {
        None => false,
        Some(prefix) => first_not_found && relative.len() > 0
            && !crate::rules::is_prefix(relative, prefix@ + seq![b'/']),
    }
}

}
