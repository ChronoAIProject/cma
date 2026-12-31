verus! {

pub open spec fn recovery_resource_owner_rule(owner: &ResourceOwner, result: RecoveryOwner) -> bool {
    match *owner {
        ResourceOwner::Person { subject } => result matches RecoveryOwner::Person(text) && text@ == subject.0@,
        ResourceOwner::Organization { subject } => result matches RecoveryOwner::Organization(text) && text@ == subject.0@,
    }
}

pub open spec fn recovery_recorded_result_rule<T>(stored: Option<T>, result: Result<T, Unrecorded>) -> bool {
    match result {
        Ok(value) => stored == Some(value),
        Err(_) => stored is None,
    }
}

} // verus!
