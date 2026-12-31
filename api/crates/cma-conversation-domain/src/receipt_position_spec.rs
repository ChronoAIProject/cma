use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn hexadecimal_digit(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 70 || 97 <= byte <= 102
}

pub open spec fn receipt_shape_rule(conversation: &str, cursor: u64, digest: &str, valid: bool) -> bool {
    let digits = digest.spec_bytes();
    valid <==> cursor > 0 && conversation.spec_bytes().len() <= 4096 && digits.len() == 64
        && (forall |i: int| 0 <= i < 64 ==> hexadecimal_digit(#[trigger] digits[i]))
}

pub open spec fn receipt_step_rule(previous: Option<RecordedReceipt>, cursor: u64, step: ReceiptStep) -> bool {
    let known = previous is Some;
    let held = previous->Some_0;
    let position = if known { held.cursor as int } else { 0int };
    let ordered = !known || held.same_stream;
    let replayed = known && ordered && (cursor < position || (cursor == position && held.same_payload));
    match step {
        ReceiptStep::Next => ordered && cursor == position + 1,
        ReceiptStep::Replayed => replayed,
        ReceiptStep::Discontinuous => !replayed && !(ordered && cursor == position + 1),
    }
}

pub open spec fn reopened_checkpoint_rule(
    recorded: u64, generation: Option<u64>, after_seq: u64, last_seq: u64, current: bool, supported: bool,
) -> bool {
    supported <==> generation is Some && (current || (recorded < generation->Some_0 && after_seq <= last_seq))
}

pub open spec fn kept_receipt_rule(arriving: Option<u64>, recorded: Option<u64>, late_terminal: bool, kept: bool) -> bool {
    kept <==> recorded is Some && (arriving is Some ==> late_terminal && arriving->Some_0 < recorded->Some_0)
}

}
