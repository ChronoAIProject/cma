use cma_conversation_service::live_recovery_selection::{
    existing_publication, live_recovery_attachment, live_recovery_watermark, lost_recording, publication_lost,
    published_connection_identity, published_target_available, reconnect_source, reconnect_target_matches,
    registry_authority_admitted, registry_remove_fenced, registry_replacement,
    registry_watermark_order, AttachmentIdentity, AttachmentSlot,
    durable_recovery_fence, prune_attachment_demand, retained_recovery_candidate, retirement_action, staged_publication_ready,
    unresolved_receiver, ConnectionEnd, ReceiverObservation, RecoveryCandidateFields,
    runtime_placement_matches, staging_action, RegistryWatermarkOrder, StagingOwner,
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
    let receipt = live_recovery_attachment(original, original, AttachmentSlot::Receipt);
    assert(receipt);
    let other_receipt = live_recovery_attachment(original, replaced, AttachmentSlot::Receipt);
    assert(!other_receipt);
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

pub fn check_registry_watermark_order(candidate: (u64, u64), retained: (u64, u64)) {
    let later = registry_watermark_order((3, 1), (2, 99));
    assert(later is Newer); // checks registry_watermark_order_rule with check_registry_watermark_order in live_recovery_selection::registry_watermarks_preserve_generation_precedence
    let older = registry_watermark_order((2, 99), (3, 1));
    assert(older is Older);
    let same = registry_watermark_order((3, 1), (3, 1));
    assert(same is Same);
    let result = registry_watermark_order(candidate, retained);
    assert(result is Same <==> candidate == retained);
}

pub fn check_registry_authority_admitted(candidate: (u64, u64), watermark: Option<(u64, u64, bool)>) {
    let fenced = registry_authority_admitted((3, 4), Some((3, 4, true)));
    assert(!fenced); // checks registry_authority_admitted_rule with check_registry_authority_admitted in live_recovery_selection::registry_watermarks_preserve_generation_precedence
    let live = registry_authority_admitted((3, 4), Some((3, 4, false)));
    assert(live);
    let newer = registry_authority_admitted((4, 1), Some((3, 4, true)));
    assert(newer);
    let absent = registry_authority_admitted((1, 1), None);
    assert(absent);
    let invalid = registry_authority_admitted((0, 1), None);
    assert(!invalid);
    let admitted = registry_authority_admitted(candidate, watermark);
    assert(admitted ==> candidate.0 > 0 && candidate.1 > 0);
}

pub fn check_lost_recording(
    expected: (&str, u64, u64), watermark: (Option<&str>, u64, u64, bool),
) {
    let ordinary_fence = lost_recording(("live", 3, 4), (None, 3, 4, true));
    assert(!ordinary_fence); // checks lost_recording_rule with check_lost_recording in live_recovery_selection::publication_recovery_requires_the_original_fence
    let exact = lost_recording(("live", 3, 4), (Some("live"), 3, 4, true));
    assert(exact);
    let stale = lost_recording(("live", 3, 4), (Some("live"), 3, 5, true));
    assert(!stale);
    let result = lost_recording(expected, watermark);
    assert(result ==> watermark.3 && watermark.1 == expected.1 && watermark.2 == expected.2);
}

pub fn check_publication_lost(
    published: bool, staged: bool, authority: (u64, u64), watermark: Option<(u64, u64, bool)>,
) {
    let held = publication_lost(false, true, (3, 4), Some((3, 4, true)));
    assert(!held); // checks publication_lost_rule with check_publication_lost in live_recovery_selection::publication_recovery_requires_the_original_fence
    let missing = publication_lost(false, false, (3, 4), Some((3, 4, true)));
    assert(missing);
    let still_current = publication_lost(false, false, (3, 4), Some((3, 4, false)));
    assert(!still_current);
    let result = publication_lost(published, staged, authority, watermark);
    assert(result ==> !published && watermark == Some((authority.0, authority.1, true)));
}

pub fn check_registry_replacement(candidate: (&str, u64, u64), retained: (&str, u64, u64)) {
    proof { reveal_strlit("old"); reveal_strlit("new"); }
    let stale = registry_replacement(("new", 3, 4), ("old", 3, 5));
    assert(stale is Stale); // checks registry_replacement_rule with check_registry_replacement in live_recovery_selection::registry_replacement_and_removal_preserve_fence_order
    let mismatch = registry_replacement(("new", 3, 5), ("old", 3, 5));
    assert(mismatch is ConversationMismatch);
    let allowed = registry_replacement(("new", 4, 1), ("old", 3, 5));
    assert(allowed is Allowed);
    let result = registry_replacement(candidate, retained);
    assert(result is ConversationMismatch ==> candidate.1 == retained.1 && candidate.0@ != retained.0@);
}

pub fn check_registry_remove_fenced(retained: (u64, u64), generation: Option<u64>, fence: u64) {
    let other = registry_remove_fenced((3, 4), Some(2), 4);
    assert(!other); // checks registry_remove_fenced_rule with check_registry_remove_fenced in live_recovery_selection::registry_replacement_and_removal_preserve_fence_order
    let exact = registry_remove_fenced((3, 4), Some(3), 4);
    assert(exact);
    let wildcard = registry_remove_fenced((3, 4), None, 5);
    assert(wildcard);
    let newer = registry_remove_fenced((3, 5), None, 4);
    assert(!newer);
    let result = registry_remove_fenced(retained, generation, fence);
    assert(result ==> retained.1 <= fence);
}

pub fn check_published_connection_identity(expected: &str, retained: &str, published: bool) {
    proof { reveal_strlit("live"); reveal_strlit("retired"); }
    let staged = published_connection_identity("live", "live", false);
    assert(!staged); // checks published_connection_identity_rule with check_published_connection_identity in live_recovery_selection::published_writers_keep_their_exact_runtime
    let foreign = published_connection_identity("live", "retired", true);
    assert(!foreign);
    let current = published_connection_identity("live", "live", true);
    assert(current);
    let result = published_connection_identity(expected, retained, published);
    assert(result ==> published && expected@ == retained@);
}

pub fn check_published_target_available(expected: (&str, u64), retained: (&str, u64), published: bool, writer: bool) {
    let stopped = published_target_available(("live", 3), ("live", 3), true, false);
    assert(!stopped); // checks published_target_available_rule with check_published_target_available in live_recovery_selection::published_writers_keep_their_exact_runtime
    let changed = published_target_available(("live", 3), ("live", 4), true, true);
    assert(!changed);
    let current = published_target_available(("live", 3), ("live", 3), true, true);
    assert(current);
    let result = published_target_available(expected, retained, published, writer);
    assert(result ==> published && expected.0@ == retained.0@ && expected.1 == retained.1);
}

pub fn check_existing_publication(writer_open: Option<bool>) {
    let closed = existing_publication(Some(false));
    assert(closed is Closed); // checks existing_publication_rule with check_existing_publication in live_recovery_selection::existing_writer_resolves_before_staging
    let active = existing_publication(Some(true));
    let missing = existing_publication(None);
    assert(active is Active && missing is InspectStaged);
    let result = existing_publication(writer_open);
    assert(result is InspectStaged <==> writer_open is None);
}

pub fn check_staged_publication_ready(input_closed: bool, task_finished: Option<bool>) {
    let missing_task = staged_publication_ready(false, None);
    assert(!missing_task); // checks staged_publication_ready_rule with check_staged_publication_ready in live_recovery_selection::staging_requires_open_input_and_unfinished_task
    let ready = staged_publication_ready(false, Some(false));
    let closed = staged_publication_ready(true, Some(false));
    let finished = staged_publication_ready(false, Some(true));
    assert(ready && !closed && !finished);
    let result = staged_publication_ready(input_closed, task_finished);
    assert(result ==> !input_closed && task_finished == Some(false));
}

pub fn check_retained_recovery_candidate(
    expected: RecoveryCandidateFields<'_>,
    observed: RecoveryCandidateFields<'_>,
) {
    let kept = retained_recovery_candidate(expected, Some(observed));
    assert(kept ==> expected.guidance_revision == observed.guidance_revision); // checks retained_recovery_candidate_rule with check_retained_recovery_candidate in live_recovery_selection::recovery_reread_requires_all_candidate_fields
    assert(kept ==> expected.agent@ == observed.agent@ && expected.sandbox@ == observed.sandbox@
        && expected.conversation@ == observed.conversation@ && expected.generation == observed.generation
        && expected.revision == observed.revision && expected.eligible == observed.eligible
        && expected.active_work == observed.active_work && expected.context_eligible == observed.context_eligible);
    let missing = retained_recovery_candidate(expected, None);
    let exact = retained_recovery_candidate(expected, Some(expected));
    proof { reveal_strlit("agent"); reveal_strlit("sandbox"); reveal_strlit("conversation"); }
    let baseline = RecoveryCandidateFields {
        agent: "agent", sandbox: "sandbox", conversation: "conversation", generation: 1,
        revision: 2, eligible: true, active_work: true, guidance_revision: 3, context_eligible: false,
    };
    let changed = retained_recovery_candidate(
        baseline, Some(RecoveryCandidateFields { guidance_revision: 4, ..baseline }),
    );
    assert(exact && !missing && !changed);
}

pub fn check_unresolved_receiver() {
    proof {
        reveal_strlit("missing_receiver");
        reveal_strlit("unpublished");
        reveal_strlit("stale_target");
        reveal_strlit("stale_owner");
        reveal_strlit("closed_sender");
    }
    let unpublished = unresolved_receiver(ReceiverObservation::Retained {
        published: false, sender_open: false,
    });
    assert(unpublished matches Some(label) && label@ == "unpublished"@); // checks unresolved_receiver_rule with check_unresolved_receiver in live_recovery_selection::unresolved_receiver_keeps_exact_trace_labels
    let staged = unresolved_receiver(ReceiverObservation::Absent { staged: true });
    let absent = unresolved_receiver(ReceiverObservation::Absent { staged: false });
    let wrong_target = unresolved_receiver(ReceiverObservation::StaleTarget);
    let wrong_owner = unresolved_receiver(ReceiverObservation::StaleOwner);
    let closed = unresolved_receiver(ReceiverObservation::Retained { published: true, sender_open: false });
    let ready = unresolved_receiver(ReceiverObservation::Retained { published: true, sender_open: true });
    assert(staged matches Some(label) && label@ == "unpublished"@);
    assert(absent matches Some(label) && label@ == "missing_receiver"@);
    assert(wrong_target matches Some(label) && label@ == "stale_target"@);
    assert(wrong_owner matches Some(label) && label@ == "stale_owner"@);
    assert(closed matches Some(label) && label@ == "closed_sender"@);
    assert(ready is None);
}

pub fn check_prune_attachment_demand(count: usize) {
    let threshold = prune_attachment_demand(1024);
    assert(threshold); // checks prune_attachment_demand_rule with check_prune_attachment_demand in live_recovery_selection::attachment_demand_prunes_at_the_original_threshold
    let below = prune_attachment_demand(1023);
    let above = prune_attachment_demand(1025);
    assert(!below && above);
    let prune = prune_attachment_demand(count);
    assert(!prune <==> count < 1024);
}

pub fn check_durable_recovery_fence(retired: u64, durable: u64, expected: Option<u64>) {
    let unpinned = durable_recovery_fence(4, 5, None);
    assert(unpinned); // checks durable_recovery_fence_rule with check_durable_recovery_fence in live_recovery_selection::durable_recovery_requires_a_newer_and_exact_fence
    let equal = durable_recovery_fence(5, 5, Some(5));
    let different = durable_recovery_fence(4, 6, Some(5));
    let exact = durable_recovery_fence(4, 5, Some(5));
    assert(!equal && !different && exact);
    let allowed = durable_recovery_fence(retired, durable, expected);
    assert(allowed ==> retired < durable);
    assert((allowed && expected is Some) ==> expected == Some(durable));
}

pub fn check_retirement_action(published: bool, staged: bool, current: bool, source: ConnectionEnd) {
    let recorder = retirement_action(true, true, true, ConnectionEnd::Recorder);
    assert(recorder is FenceRecorder); // checks retirement_action_rule with check_retirement_action in live_recovery_selection::retirement_prefers_the_exact_published_receipt
    let reconnect = retirement_action(true, false, true, ConnectionEnd::ReconnectRequest);
    let stale = retirement_action(true, true, false, ConnectionEnd::Recorder);
    let opening = retirement_action(false, true, true, ConnectionEnd::Recorder);
    let missing = retirement_action(false, false, true, ConnectionEnd::ReconnectRequest);
    assert(reconnect is FenceReconnect && stale is RemovePublished && opening is RemoveStaged && missing is Keep);
    let selected = retirement_action(published, staged, current, source);
    assert((selected is FenceRecorder || selected is FenceReconnect) <==> published && current);
}


pub fn check_runtime_placement_matches(expected: (&str, &str), agent: &str, sandbox: &str) {
    let exact = runtime_placement_matches(("agent", "box"), Some(("agent", "box")));
    let wrong_sandbox = runtime_placement_matches(("agent", "box"), Some(("agent", "foreign")));
    assert(exact && !wrong_sandbox); // checks runtime_placement_matches_rule with check_runtime_placement_matches in live_recovery_selection::verified_runtime_placement_checks_agent_and_sandbox
    let wrong_agent = runtime_placement_matches(("agent", "box"), Some(("foreign", "box")));
    let missing = runtime_placement_matches(("agent", "box"), None);
    assert(!wrong_agent && !missing);
    let actual = runtime_placement_matches(expected, Some((agent, sandbox)));
    assert(actual <==> agent@ == expected.0@ && sandbox@ == expected.1@);
}

pub fn check_staging_action(reuse: bool, former_current: bool, same_token: bool) {
    let reuse_owned = staging_action(true, StagingOwner::Same { task_finished: Some(false) });
    let closed_owned = staging_action(true, StagingOwner::Same { task_finished: Some(true) });
    assert(reuse_owned is Reuse && closed_owned is Insert); // checks staging_action_rule with check_staging_action in live_recovery_selection::staged_writer_reuse_keeps_original_authority_precedence
    let local = staging_action(true, StagingOwner::Local);
    let no_local = staging_action(false, StagingOwner::Local);
    let adopts = staging_action(false, StagingOwner::Adopting);
    let unavailable = staging_action(true, StagingOwner::Unavailable);
    assert(local is Reuse && no_local is Refuse && adopts is Insert && unavailable is Refuse);
    let no_reuse = staging_action(false, StagingOwner::Same { task_finished: None });
    assert(no_reuse is Insert);
    let different = staging_action(reuse, StagingOwner::Different { former_current, same_token });
    assert((different is Insert) <==> !former_current && !same_token);
    assert((different is Refuse) <==> former_current || same_token);
}

}
