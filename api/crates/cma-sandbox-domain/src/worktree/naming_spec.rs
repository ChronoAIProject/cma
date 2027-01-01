use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn only_digits(name: Seq<u8>, first: int, end: int) -> bool {
    forall |i: int| first <= i < end ==> b'0' <= #[trigger] name[i] <= b'9'
}

pub open spec fn number_value(name: Seq<u8>, first: int, end: int) -> int
    decreases end - first,
{
    if end <= first { 0 } else { number_value(name, first, end - 1) * 10 + name[end - 1] as int - b'0' as int }
}

pub open spec fn worktree_number_rule(name: &str, numbered: bool) -> bool {
    let bytes = name.spec_bytes();
    let prefix = "wt-".spec_bytes();
    let start = prefix.len() as int;
    let first = if start < bytes.len() && bytes[start] == b'+' { start + 1 } else { start };
    let end = bytes.len() as int;
    numbered <==> start <= end && bytes.take(start) == prefix && first < end && only_digits(bytes, first, end)
        && 0 < number_value(bytes, first, end) <= u64::MAX
}

pub open spec fn worktree_branch_rule(branch: &str, name: &str, own: bool) -> bool {
    own <==> branch.spec_bytes() == "cma/".spec_bytes() + name.spec_bytes()
}

} // verus!
