verus! {

pub open spec fn reply_preview_step_rule(
    character: char, count: usize, pending_space: bool, step: ReplyPreviewStep,
) -> bool {
    let whitespace = character.is_whitespace();
    let point = (character as u32) as int;
    let hidden = point < 32 || (127 <= point <= 159)
        || (0x202a <= point <= 0x202e) || (0x2066 <= point <= 0x2069);
    let required = count as int + if pending_space { 2int } else { 1int };
    match step {
        ReplyPreviewStep::Whitespace { pending_space } => whitespace && pending_space == (count > 0),
        ReplyPreviewStep::Ignore => !whitespace && hidden,
        ReplyPreviewStep::Truncate => !whitespace && !hidden && required > 240,
        ReplyPreviewStep::Append { leading_space } => !whitespace && !hidden && required <= 240
            && leading_space == pending_space,
    }
}

} // verus!
