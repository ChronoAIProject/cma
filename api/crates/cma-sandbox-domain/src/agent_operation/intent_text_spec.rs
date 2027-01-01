use vstd::utf8::encode_utf8;

verus! {

pub open spec fn operation_guidance_text(text: Seq<char>) -> bool {
    let bytes = encode_utf8(text);
    0 < bytes.len() <= 16 * 1024
        && forall|i: int| 0 <= i < bytes.len() ==> #[trigger] bytes[i] != 0
}

pub open spec fn operation_guidance_rule(text: &str, valid: bool) -> bool {
    valid == operation_guidance_text(text@)
}

pub open spec fn operation_guidance_history_rule(history: Seq<String>, valid: bool) -> bool {
    valid == (history.len() <= 8
        && forall|i: int| 0 <= i < history.len() ==> operation_guidance_text((#[trigger] history[i])@))
}

pub open spec fn operation_directory_rule(directory: Option<&str>, valid: bool) -> bool {
    valid == match directory {
        None => true,
        Some(directory) => {
            let bytes = encode_utf8(directory@);
            0 < bytes.len() <= 4096 && bytes[0] == 47
                && forall|i: int| 0 <= i < bytes.len() ==> #[trigger] bytes[i] != 0
        },
    }
}

}
