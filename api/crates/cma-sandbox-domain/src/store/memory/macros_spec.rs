verus! {

pub open spec fn create_record_rule(
    revision: u64, occupied: bool, result: Result<(), SandboxStoreError>,
) -> bool {
    let correct = (result == Ok(()) <==> revision == 1 && !occupied)
        && (result == Err(SandboxStoreError::Duplicate) <==> revision == 1 && occupied)
        && (result == Err(SandboxStoreError::Conflict) <==> revision != 1);
    correct
}

pub open spec fn save_record_rule(
    current: Option<u64>, expected: u64, submitted: u64, result: Result<(), SandboxStoreError>,
) -> bool {
    let successor = current == Some(expected) && submitted as int == expected as int + 1;
    let correct = (result == Err(SandboxStoreError::NotFound) <==> current.is_none())
        && (result == Ok(()) <==> successor)
        && (result == Err(SandboxStoreError::Conflict) <==> current.is_some() && !successor);
    correct
}

}
