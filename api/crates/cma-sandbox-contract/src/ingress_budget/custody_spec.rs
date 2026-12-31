verus! {

pub open spec fn release_slot_rule<T>(before: Option<T>, after: Option<T>, released: Option<T>) -> bool {
    after.is_none() && released == before
}


pub open spec fn custody_identity_rule(left: usize, right: usize, same: bool) -> bool {
    same <==> left == right
}

}
