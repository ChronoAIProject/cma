verus! {

pub open spec fn runtime_state_is_running(bytes: Seq<u8>) -> bool {
    &&& bytes.len() == 7
    &&& (bytes[0] == b'r' || bytes[0] == b'R')
    &&& (bytes[1] == b'u' || bytes[1] == b'U')
    &&& (bytes[2] == b'n' || bytes[2] == b'N')
    &&& (bytes[3] == b'n' || bytes[3] == b'N')
    &&& (bytes[4] == b'i' || bytes[4] == b'I')
    &&& (bytes[5] == b'n' || bytes[5] == b'N')
    &&& (bytes[6] == b'g' || bytes[6] == b'G')
}

}
