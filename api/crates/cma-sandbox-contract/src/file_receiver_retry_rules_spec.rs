verus! {

pub open spec fn receiver_retry_window_rule(seconds: u64) -> bool {
    seconds == 8
}

pub open spec fn receiver_hex_byte(byte: u8) -> bool {
    (48 <= byte <= 57) || (65 <= byte <= 70) || (97 <= byte <= 102)
}

pub open spec fn receiver_retry_digest(digest: Seq<u8>) -> bool {
    &&& digest.len() == 64
    &&& forall|i: int| 0 <= i < digest.len() ==> receiver_hex_byte(#[trigger] digest[i])
}

pub open spec fn receiver_retry_digest_rule(digest: Seq<u8>, accepted: bool) -> bool {
    accepted <==> receiver_retry_digest(digest)
}

pub open spec fn receiver_retry_frame_rule(
    operation: RetryOperation, frame: RetryFrame<'_>, allowed: bool,
) -> bool {
    let edit = match frame {
        RetryFrame::WriteFile { directory, expected } =>
            !directory && expected.is_some() && receiver_retry_digest(expected.unwrap()@),
        _ => false,
    };
    allowed <==> frame is Status
        || operation is Read && (frame is ListFiles || frame is ReadFile)
        || operation is ConditionalWrite && edit
}

pub open spec fn receiver_retry_take_rule(
    remaining: Option<(u64, u32)>, used: bool, consumed: bool,
) -> bool {
    consumed <==> !used && remaining.is_some()
        && 0 < remaining.unwrap().0 as int * 1_000_000_000 + remaining.unwrap().1
}

}
