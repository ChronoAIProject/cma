verus! {

pub open spec fn shared_owner_belongs_rule(admitted: bool, observed: Option<bool>, owned: bool) -> bool {
    owned <==> admitted && observed == Some(true)
}

pub open spec fn shared_owner_identity_rule(left_admitted: bool, right_admitted: bool, pointer: Option<bool>, same: bool) -> bool {
    same <==> left_admitted == right_admitted && pointer == Some(true)
}

pub open spec fn shared_owner_bytes_rule(admitted: bool, requested: usize, bytes: usize) -> bool {
    bytes == if admitted { requested } else { 0 }
}

}
