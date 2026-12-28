verus! {
pub open spec fn version_result(value: u32, result: ProtocolResult<()>) -> bool {
    result == if value == 1 { Ok(()) } else { Err(ProtocolError::Unsupported) }
}
}
