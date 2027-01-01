verus! {
    pub open spec fn safe_integer_rule(number: u64) -> bool {
        0 < number < 9_007_199_254_740_992
    }

    pub open spec fn timestamp_rule(value: u128) -> bool {
        value <= 999_999_999_999_999_999_999_999_999_999
    }

    pub open spec fn decimal_rule(bytes: Seq<u8>) -> bool {
        1 <= bytes.len() <= 30 && (bytes[0] != b'0' || bytes.len() == 1)
            && forall|i: int| 0 <= i < bytes.len() ==> 48 <= #[trigger] bytes[i] <= 57
    }

    pub open spec fn hex_rule(bytes: Seq<u8>, length: usize) -> bool {
        bytes.len() == length && forall|i: int| 0 <= i < bytes.len()
            ==> (48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102)
    }

    pub open spec fn build_rule(version: u16, declared: Seq<u8>, running: Seq<u8>) -> bool {
        version == 1 && declared =~= running && hex_rule(running, 40)
    }

    pub open spec fn alphanumeric(byte: u8) -> bool {
        48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122
    }

    pub open spec fn identifier_byte(byte: u8) -> bool {
        alphanumeric(byte) || byte == b'-' || byte == b'.' || byte == b':' || byte == b'_'
    }

    pub open spec fn identifier_rule(bytes: Seq<u8>) -> bool {
        1 <= bytes.len() <= 128 && alphanumeric(bytes[0])
            && forall|i: int| 0 <= i < bytes.len() ==> identifier_byte(#[trigger] bytes[i])
    }

    pub open spec fn path_start(byte: u8) -> bool {
        alphanumeric(byte) || byte == b'_' || byte == b'-'
    }

    pub open spec fn path_byte(byte: u8) -> bool {
        path_start(byte) || byte == b'.' || byte == b'/'
    }

    pub open spec fn valid_component_start(bytes: Seq<u8>, start: int) -> bool {
        start < bytes.len() && bytes[start] != b'/'
            && (bytes[start] != b'.' || (start + 1 < bytes.len() && bytes[start + 1] != b'/'
                && (bytes[start + 1] != b'.' || (start + 2 < bytes.len() && bytes[start + 2] != b'/'))))
    }

    pub open spec fn path_rule(bytes: Seq<u8>) -> bool {
        1 <= bytes.len() <= 256 && path_start(bytes[0])
            && (forall|i: int| 0 <= i < bytes.len() ==> path_byte(#[trigger] bytes[i]))
            && (forall|i: int| 0 <= i < bytes.len() && #[trigger] bytes[i] == b'/'
                ==> valid_component_start(bytes, i + 1))
    }
}
