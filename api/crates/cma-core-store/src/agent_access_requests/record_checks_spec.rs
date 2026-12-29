verus! {

pub open spec fn request_envelope_identity(
    envelope_id: Option<&str>, record_id: &str, matches: bool,
) -> bool {
    &&& (envelope_id.is_none() ==> !matches)
    &&& (envelope_id.is_some() ==> (matches <==> envelope_id.unwrap()@ == record_id@))
}

pub open spec fn connection_binding_identity(
    request_sandbox: &str,
    expected_revision: Option<u64>,
    connection_present: bool,
    binding: Option<(&str, u64)>,
    matches: bool,
) -> bool {
    &&& (binding.is_none() ==> matches)
    &&& (binding.is_some() ==> {
        let (sandbox, revision) = binding.unwrap();
        &&& (matches ==> connection_present)
        &&& (matches ==> sandbox@ == request_sandbox@)
        &&& (matches ==> expected_revision == Some(revision))
        &&& (connection_present && sandbox@ == request_sandbox@ && expected_revision == Some(revision)
            ==> matches)
    })
}

}
