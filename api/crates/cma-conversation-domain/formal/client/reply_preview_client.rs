use cma_conversation_domain::{finish_reply_preview, reply_preview_step, ReplyPreviewStep};

verus! {

pub fn check_reply_preview_step(character: char, count: usize, pending_space: bool) {
    let observed = reply_preview_step(character, count, pending_space);
    let leading = reply_preview_step(' ', 0, true);
    let between = reply_preview_step('\n', 8, false);
    let control = reply_preview_step('\0', 240, false);
    let bidi = reply_preview_step('\u{202e}', 0, false);
    let full = reply_preview_step('x', 240, false);
    let fits = reply_preview_step('é', 239, false);
    let separated = reply_preview_step('é', 238, true);
    let space_uses_slot = reply_preview_step('é', 239, true);
    let ghost effect_fits = match observed {
        ReplyPreviewStep::Append { leading_space } => leading_space == pending_space
            && count as int + 1 + (if leading_space { 1int } else { 0int }) <= 240,
        ReplyPreviewStep::Truncate => count as int + (if pending_space { 1int } else { 0int }) >= 240,
        _ => true,
    };
    let ghost literal_actions_match = leading == (ReplyPreviewStep::Whitespace { pending_space: false })
        && between == (ReplyPreviewStep::Whitespace { pending_space: true })
        && control is Ignore && bidi is Ignore && full is Truncate && space_uses_slot is Truncate
        && fits == (ReplyPreviewStep::Append { leading_space: false })
        && separated == (ReplyPreviewStep::Append { leading_space: true });
    assert(effect_fits && literal_actions_match); // checks reply_preview_step_rule with check_reply_preview_step in reply_preview::preview_scalar_action_preserves_space_and_the_scalar_budget
}

pub fn check_finish_reply_preview() {
    let blank = finish_reply_preview(1u64, 0, false);
    let complete = finish_reply_preview(2u64, 3, false);
    let cut = finish_reply_preview(3u64, 240, true);
    assert(blank == None && complete == Some((2, false)) && cut == Some((3, true))); // checks finish_reply_preview_rule with check_finish_reply_preview in reply_preview::preview_retains_only_nonempty_or_truncated_text
}

} // verus!
