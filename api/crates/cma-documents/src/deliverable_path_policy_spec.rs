verus! {

pub open spec fn deliverable_home_offset_result(
    path: Seq<u8>,
    sandbox_home: Seq<u8>,
    result: Option<usize>,
) -> bool {
    let home = crate::rules::is_prefix(path, sandbox_home)
        && crate::rules::is_prefix(path, b"/home/"@);
    result == if home { Some(6) } else { None }
}

pub open spec fn deliverable_path_route_result(
    path: Seq<u8>,
    sandbox_home: Seq<u8>,
    sandbox_root: Seq<u8>,
    route: DeliverablePathRoute,
) -> bool {
    let roots = set![b""@, b"."@, b"./"@, sandbox_home, sandbox_root];
    let home_relative = crate::rules::is_prefix(path, sandbox_home)
        && crate::rules::is_prefix(path, b"/home/"@);
    let dot_relative = crate::rules::is_prefix(path, b"./"@);
    &&& (route is RefuseRoot) == roots.contains(path)
    &&& (route is HomeRelative) == (!roots.contains(path) && home_relative)
    &&& (route is Relative) == (!roots.contains(path) && !home_relative)
    &&& route is HomeRelative ==> route->HomeRelative_0 == 6
    &&& route is Relative ==> route->Relative_0 == if dot_relative { 2 } else { 0 }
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
