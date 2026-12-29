verus! {

pub open spec fn claim_receipt_uid_rule(observed: Option<&str>, retained: &str) -> bool {
    match observed {
        Some(current) => current@ == retained@,
        None => false,
    }
}

pub open spec fn claim_receipt_assignment_rule(observed: Option<&str>, retained: Option<&str>) -> bool {
    match retained {
        Some(name) => observed.is_some() && observed->Some_0@ == name@,
        None => true,
    }
}

}
