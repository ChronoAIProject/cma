use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn image_rotation_fields_rule(
    id: &str, time: Option<u64>, version: &str, result: Result<(), SandboxStoreError>,
) -> bool {
    let supplied = exists|i: int| 0 <= i < id@.len() && !(#[trigger] id@[i]).is_whitespace();
    let named = exists|i: int| 0 <= i < version@.len() && !(#[trigger] version@[i]).is_whitespace();
    let valid = supplied && time is Some && named && version.spec_bytes().len() <= 512;
    &&& (result == Ok(()) <==> valid)
    &&& (result is Err <==> !valid)
    &&& result is Err ==> match result {
        Err(SandboxStoreError::InvalidTransaction(message)) => message@ == "sandbox maintenance request is invalid"@,
        _ => false,
    }
}

}
