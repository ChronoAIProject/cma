use crate::AuthError;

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

pub open spec fn permission_requirement(
    grants: Seq<String>,
    requested: Seq<char>,
    admin: Seq<char>,
    result: Result<(), AuthError>,
) -> bool {
    if permission_result(grants, requested, admin, true) {
        result == Ok(())
    } else {
        result == Err(AuthError::Forbidden)
    }
}

}
