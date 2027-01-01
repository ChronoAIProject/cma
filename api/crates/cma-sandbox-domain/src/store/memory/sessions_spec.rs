use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn session_nonblank(text: &str) -> bool {
    exists|i: int| 0 <= i < text@.len() && !(#[trigger] text@[i]).is_whitespace()
}

pub open spec fn session_dimensions_rule(
    sandbox: &str, session: &str, result: Result<(), SandboxStoreError>,
) -> bool {
    let valid = session_nonblank(sandbox) && session_nonblank(session) && session.spec_bytes().len() <= 128;
    &&& (result == Ok(()) <==> valid)
    &&& (result is Err <==> !valid)
    &&& result is Err ==> match result {
        Err(SandboxStoreError::InvalidTransaction(message)) => message@ == "sandbox session request is invalid"@,
        _ => false,
    }
}

pub open spec fn session_lease_rule(
    expiry: Option<u64>, result: Result<(), SandboxStoreError>,
) -> bool {
    &&& (result == Ok(()) <==> expiry is Some)
    &&& (result is Err <==> expiry is None)
    &&& result is Err ==> match result {
        Err(SandboxStoreError::InvalidTransaction(message)) => message@ == "sandbox session request is invalid"@,
        _ => false,
    }
}

pub open spec fn session_open_rule(
    status: Option<SandboxStatus>, occupied: bool, result: Result<(), SandboxStoreError>,
) -> bool {
    let available = status is Some && status->0 is Active && !occupied;
    &&& (result == Ok(()) <==> available)
    &&& (result == Err(SandboxStoreError::NotFound) <==> status is None)
    &&& (result == Err(SandboxStoreError::Conflict) <==> status is Some && !available)
}

pub open spec fn session_stored_rule(stored: bool, result: Result<(), SandboxStoreError>) -> bool {
    result == if stored { Ok(()) } else { Err(SandboxStoreError::NotFound) }
}

pub open spec fn session_observation_rule(
    observed: Option<u64>, result: Result<u64, SandboxStoreError>,
) -> bool {
    match observed {
        Some(time) => result == Ok(time),
        None => match result {
            Err(SandboxStoreError::InvalidTransaction(message)) => message@ == "sandbox session observation is invalid"@,
            _ => false,
        },
    }
}

pub open spec fn session_expiry_rule(expiry: Option<u64>, observed: u64, result: bool) -> bool {
    result == (expiry is Some && observed < expiry->0)
}

pub open spec fn session_maintenance_rule(
    sandbox: &str, stored: &str, expiry: Option<u64>, observed: u64, result: bool,
) -> bool {
    result == (sandbox@ == stored@ && expiry is Some && expiry->0 > observed)
}

}
