use cma_conversation_service::live_recovery_selection::{
    live_recovery_attachment, live_recovery_watermark, reconnect_source, reconnect_target_matches,
    AttachmentIdentity, AttachmentSlot, ConnectionEnd,
};

verus! {

pub fn check_reconnect_source() {
    let stale = reconnect_source(Some(false));
    assert(stale.is_none()); // checks reconnect_source_is with check_reconnect_source in live_recovery_selection::reconnect_selects_the_retained_writer
    let exact = reconnect_source(Some(true));
    assert(matches!(exact, Some(ConnectionEnd::Recorder)));
    let target_only = reconnect_source(None);
    assert(matches!(target_only, Some(ConnectionEnd::ReconnectRequest)));
}

pub fn check_reconnect_source_general(channel_matches: Option<bool>) {
    let result = reconnect_source(channel_matches);
    assert(result.is_none() == matches!(channel_matches, Some(false)));
    assert(matches!(result, Some(ConnectionEnd::Recorder)) == matches!(channel_matches, Some(true)));
    assert(matches!(result, Some(ConnectionEnd::ReconnectRequest)) == channel_matches.is_none());
}

pub fn check_reconnect_target_matches(expected: (&str, u64), retained: (&str, u64)) {
    proof { reveal_strlit("active"); reveal_strlit("retired"); }
    let wrong = reconnect_target_matches(("active", 3), ("active", 4));
    assert(!wrong); // checks reconnect_target_matches_rule with check_reconnect_target_matches in live_recovery_selection::reconnect_selects_the_retained_writer
    let foreign = reconnect_target_matches(("active", 3), ("retired", 3));
    assert(!foreign);
    let current = reconnect_target_matches(("active", 3), ("active", 3));
    assert(current);
    let result = reconnect_target_matches(expected, retained);
    assert(result ==> expected.0@ == retained.0@ && expected.1 == retained.1);
}

pub fn check_live_recovery_attachment(
    expected: AttachmentIdentity<'_>, retained: AttachmentIdentity<'_>, slot: AttachmentSlot,
) {
    let original = AttachmentIdentity { conversation: "live", generation: 3, fence: 4, nonce: 5 };
    let replaced = AttachmentIdentity { nonce: 6, ..original };
    let visible = AttachmentSlot::Published { visible: true };
    let stale = live_recovery_attachment(original, replaced, visible);
    assert(!stale); // checks live_recovery_attachment_rule with check_live_recovery_attachment in live_recovery_selection::recovery_retains_only_its_exact_attachment_and_owner
    let retained_current = live_recovery_attachment(original, original, visible);
    assert(retained_current);
    let staged = live_recovery_attachment(original, original, AttachmentSlot::Staged { activated: false });
    assert(staged);
    let already_activated = live_recovery_attachment(original, original, AttachmentSlot::Staged { activated: true });
    assert(!already_activated);
    let matches = live_recovery_attachment(expected, retained, slot);
    assert(matches ==> expected.conversation@ == retained.conversation@ && expected.generation == retained.generation
        && expected.fence == retained.fence && expected.nonce == retained.nonce);
}

pub fn check_live_recovery_watermark(generation: u64, fence: u64, watermark: Option<(u64, u64, bool)>) {
    let fenced = live_recovery_watermark(3, 4, Some((3, 4, true)));
    assert(!fenced); // checks live_recovery_watermark_rule with check_live_recovery_watermark in live_recovery_selection::recovery_retains_only_its_exact_attachment_and_owner
    let current = live_recovery_watermark(3, 4, Some((3, 4, false)));
    assert(current);
    let stale = live_recovery_watermark(3, 4, Some((3, 5, false)));
    assert(!stale);
    let result = live_recovery_watermark(generation, fence, watermark);
    assert(result ==> watermark == Some((generation, fence, false)));
}

}
