use crate::enforcement::same_bytes;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn path_part_matches(left: PathPart<'_>, right: PathPart<'_>) -> bool {
    match (left, right) {
        (PathPart::Normal(a), PathPart::Normal(b)) | (PathPart::Prefix(a), PathPart::Prefix(b)) =>
            same_bytes(a@, b@),
        (PathPart::Root, PathPart::Root)
        | (PathPart::Current, PathPart::Current)
        | (PathPart::Parent, PathPart::Parent) => true,
        _ => false,
    }
}

pub open spec fn exact_path_part_rule(left: PathPart<'_>, right: PathPart<'_>, matched: bool) -> bool {
    &&& (matched && left is Normal ==> right is Normal)
    &&& (matched && !(left is Normal && !(right is Normal)) ==> path_part_matches(left, right))
    &&& (path_part_matches(left, right) ==> matched)
}

pub open spec fn path_window(
    left: Seq<PathPart<'_>>, left_start: int, right: Seq<PathPart<'_>>, right_start: int, count: int,
) -> bool {
    &&& 0 <= left_start && 0 <= right_start && 0 <= count
    &&& left_start + count <= left.len() && right_start + count <= right.len()
    &&& (forall|i: int| 0 <= i < count ==>
        path_part_matches(#[trigger] left[left_start + i], #[trigger] right[right_start + i]))
}

pub open spec fn path_component_window_rule(
    left: &[PathPart<'_>], left_start: usize, right: &[PathPart<'_>], right_start: usize,
    count: usize, matched: bool,
) -> bool {
    let exact = path_window(left@, left_start as int, right@, right_start as int, count as int);
    &&& (matched ==> count as int <= left@.len())
    &&& (matched && count as int <= left@.len() ==> exact)
    &&& (exact ==> matched)
}

pub open spec fn public_home_prefix(home: Seq<PathPart<'_>>) -> int {
    if home.len() == 3
        && path_window(home, 0, seq![PathPart::Root, PathPart::Normal(b"home"), PathPart::Normal(b"cma")], 0, 3)
    {
        2
    } else {
        home.len() as int
    }
}

pub open spec fn runtime_root_coverage_rule(
    home: &[PathPart<'_>], root: &[PathPart<'_>], requested: &[PathPart<'_>], remove: bool, private: bool,
) -> bool {
    let prefix = public_home_prefix(home@);
    let contained = path_window(root@, 0, home@, 0, prefix);
    let at_or_inside = path_window(requested@, 0, root@, prefix, root@.len() - prefix);
    let ancestor = path_window(root@, prefix, requested@, 0, requested@.len() as int);
    &&& (private ==> contained)
    &&& (private && contained ==> at_or_inside || (remove && ancestor))
    &&& (contained && (at_or_inside || (remove && ancestor)) ==> private)
}

pub open spec fn runtime_state_coverage_rule(
    home: &[PathPart<'_>], state: &[PathPart<'_>], checkpoint: &[PathPart<'_>],
    requested: &[PathPart<'_>], remove: bool, private: bool,
) -> bool {
    let state_private = runtime_root_coverage_rule(home, state, requested, remove, true);
    let checkpoint_private = runtime_root_coverage_rule(home, checkpoint, requested, remove, true);
    &&& (private && !state_private ==> checkpoint_private)
    &&& (private && state_private ==> state_private || checkpoint_private)
    &&& (state_private || checkpoint_private ==> private)
}

pub open spec fn observed_relative_path_rule(
    original: &str, converted: Option<&str>, components: &[PathPart<'_>], allowed: bool,
) -> bool {
    let exact = converted is Some && converted->Some_0@ == original@;
    let bytes = original.spec_bytes();
    let envelope = 1 <= bytes.len() <= 1024
        && (forall|i: int| 0 <= i < bytes.len() ==> !(#[trigger] bytes[i] == 0 || bytes[i] == 92));
    let normal = forall|i: int| 0 <= i < components@.len() ==> (#[trigger] components@[i]) is Normal;
    &&& (allowed ==> exact && envelope)
    &&& (allowed ==> normal)
    &&& (exact && envelope && normal ==> allowed)
}

pub open spec fn descriptor_removal_plan_rule(
    mode: u32, type_mask: u32, directory_type: u32, recursive: bool, depth: usize, plan: RemovalKind,
) -> bool {
    let dir = mode & type_mask == directory_type;
    &&& ((plan is Leaf) <==> !dir)
    &&& ((plan is Directory) <==> (dir && !recursive))
    &&& (plan is Descend ==> recursive)
    &&& (plan is Descend && recursive ==> dir && depth < usize::MAX)
    &&& (dir && recursive && depth < usize::MAX ==> plan is Descend)
    &&& ((plan is Exhausted) <==> (dir && recursive && depth == usize::MAX))
    &&& (match plan { RemovalKind::Descend(next) => next as int == (depth as int) + 1, _ => true })
}

pub open spec fn descriptor_device_inode_rule(
    initial_device: u64, initial_inode: u64, current_device: u64, current_inode: u64, matched: bool,
) -> bool {
    &&& (matched ==> initial_device == current_device)
    &&& (matched ==> initial_inode == current_inode)
    &&& (initial_device == current_device && initial_inode == current_inode ==> matched)
}

pub open spec fn descriptor_file_version_rule(
    observed: Seq<u8>, retained: Seq<u8>, matched: bool,
) -> bool {
    matched == (observed == retained)
}

}
