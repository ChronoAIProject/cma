verus! {

pub open spec fn startup_capability_prefix() -> Seq<u8> {
    seq![b'c', b'm', b'a', b'_', b'a', b't', b'_']
}

pub open spec fn startup_capability_digit(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
}

pub open spec fn startup_endpoint_fields(parsed: &ParsedStartupEndpoint<'_>) -> bool {
    &&& parsed.scheme@ == "https"@
    &&& parsed.host.is_some()
    &&& parsed.username@.len() == 0
    &&& parsed.password.is_none()
    &&& parsed.query.is_none()
    &&& parsed.fragment.is_none()
    &&& parsed.path@ == "/api/v1/agent-tools"@
}

pub open spec fn startup_access_admission(
    length: usize, parsed: Option<ParsedStartupEndpoint<'_>>, capability: Seq<u8>, result: Result<(), StartupAccessToolRefusal>,
) -> bool {
    let permitted = length <= 2048
        && (match parsed {
            Some(fields) => startup_endpoint_fields(&fields),
            None => false,
        })
        && capability.len() == 71
        && capability.take(7) == startup_capability_prefix()
        && (forall |i: int| 7 <= i < 71 ==> startup_capability_digit(#[trigger] capability[i]));
    result == if permitted { Ok(()) } else { Err(StartupAccessToolRefusal) }
}

}
