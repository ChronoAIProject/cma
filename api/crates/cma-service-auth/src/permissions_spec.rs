verus! {

pub open spec fn permission_result(
    grants: Seq<String>,
    requested: Seq<char>,
    admin: Seq<char>,
    allowed: bool,
) -> bool {
    allowed == (exists |i: int| 0 <= i < grants.len()
        && ((#[trigger] grants[i])@ == requested || (grants[i])@ == admin))
}

}
