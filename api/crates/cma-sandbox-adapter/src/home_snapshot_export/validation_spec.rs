verus! {

pub open spec fn snapshot_export_capture_rule(
    seconds: Option<i64>, ready: bool, generation: u64, result: Option<i64>,
) -> bool {
    let authorized = ready && generation != 0 && seconds.is_some();
    &&& authorized ==> result == seconds
    &&& result.is_some() ==> authorized && result == seconds
}

pub open spec fn snapshot_export_clock_rule(seconds: i64, result: Option<u64>) -> bool {
    &&& seconds >= 0 ==> result == Some(seconds as u64)
    &&& result.is_some() ==> seconds >= 0 && result->Some_0 as int == seconds as int
}

pub open spec fn snapshot_export_count_rule(count: usize, accepted: bool) -> bool {
    &&& count <= 256 ==> accepted
    &&& accepted ==> count <= 256
}

pub open spec fn snapshot_export_agent_byte(byte: u8) -> bool {
    ||| b'A' <= byte <= b'Z'
    ||| b'a' <= byte <= b'z'
    ||| b'0' <= byte <= b'9'
    ||| byte == b'.'
    ||| byte == b'_'
    ||| byte == b'-'
}

pub open spec fn snapshot_export_agent_rule(bytes: Seq<u8>, accepted: bool) -> bool {
    let width = 1 <= bytes.len() <= 64;
    let name_bytes = forall|i: int| 0 <= i < bytes.len() ==> snapshot_export_agent_byte(#[trigger] bytes[i]);
    &&& width && bytes[0] != b'.' && name_bytes ==> accepted
    &&& accepted ==> width && bytes[0] != b'.' && name_bytes
}

}
