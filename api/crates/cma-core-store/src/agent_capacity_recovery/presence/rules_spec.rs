verus! {

pub open spec fn recovery_collection_listed_rule(names: &[&str], wanted: &str, listed: bool) -> bool {
    listed <==> exists |i: int| 0 <= i < names@.len() && (#[trigger] names@[i])@ == wanted@
}

}
