use layer2_core::sandbox::{AgentOperationDelivery, AgentOperationKind};
use retained_attachment_producer::recording_rules::{
    attachment_recording, AttachmentObservation, AttachmentRecording, ContextReplayRefusal,
};
use vstd::prelude::*;

verus! {
fn check_attachment_recording(settled: u64) {
    let success = attachment_recording(AttachmentObservation::ContextReplay(Ok(settled)));
    let stale = attachment_recording::<()>(AttachmentObservation::ContextReplay(Err(ContextReplayRefusal{stale_authority: true, conflict: false})));
    let conflict = attachment_recording::<()>(AttachmentObservation::ContextReplay(Err(ContextReplayRefusal{stale_authority: false, conflict: true})));
    let refused = attachment_recording::<()>(AttachmentObservation::ContextReplay(Err(ContextReplayRefusal{stale_authority: false, conflict: false})));
    let both = attachment_recording::<()>(AttachmentObservation::ContextReplay(Err(ContextReplayRefusal{stale_authority: true, conflict: true})));
    let fenced = attachment_recording::<()>(AttachmentObservation::Published(Some((AgentOperationKind::UpdateSettings, AgentOperationDelivery::DispatchFenced))));
    let recovering = attachment_recording::<()>(AttachmentObservation::Published(Some((AgentOperationKind::UpdateSettings, AgentOperationDelivery::RecoveryRequired))));
    let confirmed = attachment_recording::<()>(AttachmentObservation::Published(Some((AgentOperationKind::UpdateSettings, AgentOperationDelivery::WriteConfirmed))));
    let different = attachment_recording::<()>(AttachmentObservation::Published(Some((AgentOperationKind::RefreshContext, AgentOperationDelivery::RecoveryRequired))));
    let absent = attachment_recording::<()>(AttachmentObservation::Published(None));
    assert(success == AttachmentRecording::Continue(settled) && stale is Conflict && conflict is Conflict && refused is OfferUnpublished && both is Conflict && fenced is SkipPending && recovering is SkipPending && confirmed is OfferPublished && different is OfferPublished && absent is OfferPublished); // checks attachment_recording_rule with check_attachment_recording in sandbox::agent_worker_tests::sdk_conformance_tests::retained_context_tests::retained_context_reload_refusal_preserves_one_choice_notice
}
}
