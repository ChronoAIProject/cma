verus! {

pub open spec fn create_record_rule(
    revision: u64, occupied: bool, result: Result<(), SandboxStoreError>,
) -> bool {
    let correct = (result == Ok(()) <==> revision == 1 && !occupied)
        && (result == Err(SandboxStoreError::Duplicate) <==> revision == 1 && occupied)
        && (result == Err(SandboxStoreError::Conflict) <==> revision != 1);
    correct
}

pub open spec fn reserved_creation_rule(
    reserved: bool, revision: u64, occupied: bool, result: Result<(), SandboxStoreError>,
) -> bool {
    &&& (result == Ok(()) <==> !reserved && revision == 1 && !occupied)
    &&& (result == Err(SandboxStoreError::Duplicate) <==> reserved || (revision == 1 && occupied))
    &&& (result == Err(SandboxStoreError::Conflict) <==> !reserved && revision != 1)
}

pub open spec fn guarded_save_rule(
    guarded: Option<Result<u64, SandboxStoreError>>, expected: u64, submitted: u64,
    result: Result<(), SandboxStoreError>,
) -> bool {
    let allowed = guarded == Some(Ok(expected)) && submitted as int == expected as int + 1;
    &&& (result == Err(SandboxStoreError::NotFound) <==> guarded is None)
    &&& (result == Ok(()) <==> allowed)
    &&& (result == Err(SandboxStoreError::Conflict) <==> guarded is Some && !allowed)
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
