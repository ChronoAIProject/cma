use crate::filesystem_rules::path_window;

verus! {

pub open spec fn isolation_ancestor_rule(
    ancestors: Seq<(u64, u64)>, target: (u64, u64), found: bool,
) -> bool {
    found <==> exists|i: int| 0 <= i < ancestors.len() && #[trigger] ancestors[i] == target
}

pub open spec fn isolation_root_rule(
    destination: Seq<PathPart<'_>>, protected: Seq<PathPart<'_>>,
    expected: (u64, u64), observed: (u64, u64), ancestors: Seq<(u64, u64)>, result: ProtectedRoot,
) -> bool {
    let overlap = path_window(destination, 0, protected, 0, protected.len() as int)
        || path_window(protected, 0, destination, 0, destination.len() as int)
        || isolation_ancestor_rule(ancestors, expected, true);
    &&& (result is Changed <==> observed != expected)
    &&& (result is Overlap <==> observed == expected && overlap)
    &&& (result is Separate <==> observed == expected && !overlap)
}

pub open spec fn isolation_depth_rule(count: usize, allowed: bool) -> bool {
    allowed <==> count <= 255
}

pub open spec fn isolation_lineage_rule(
    ancestors: Seq<(u64, u64)>, current: (u64, u64), step: LineageStep,
) -> bool {
    let root = 0 < ancestors.len() && ancestors.last() == current;
    let seen = isolation_ancestor_rule(ancestors, current, true);
    &&& (step is Root <==> root)
    &&& (step is Cycle <==> !root && seen)
    &&& (step is Descend <==> !root && !seen)
}

}
