//! Publication of an exact live attachment under its caller's registry guard.

use crate::handoff_recovery::recovery_response;
use crate::live_recovery_selection::{
    existing_publication, publication_lost, staged_publication_ready, ExistingPublication,
};
use crate::operation_commit::rules::operation_last_sequence;
use std::future::Future;

/// Registry operations supplied while the caller holds its original lock.
pub trait PublicationState {
    type Attachment;
    type Entry;
    type Activation;
    type ActivationError;

    fn published_writer_open(&self, attachment: &Self::Attachment) -> Option<bool>;
    fn take_exact_staged(&mut self, attachment: &Self::Attachment) -> Option<Self::Entry>;
    fn input_closed(entry: &Self::Entry) -> bool;
    fn task_finished(entry: &Self::Entry) -> bool;
    fn take_activation(entry: &mut Self::Entry) -> Option<Self::Activation>;
    fn activate(
        activation: Self::Activation,
        attachment: &Self::Attachment,
    ) -> Result<(), Self::ActivationError>;
    fn insert_published(
        &mut self,
        attachment: &Self::Attachment,
        entry: Self::Entry,
    ) -> Option<Self::Entry>;
    fn abort(entry: Self::Entry);
}

/// Confirm an existing writer or promote an exact staged attachment.
// formal: core — Apply the checked writer and staging results before activation and replacement. | live_recovery_selection::staged_publication_ready
pub fn publish<S: PublicationState>(state: &mut S, attachment: &S::Attachment) -> bool {
    let writer_open = state.published_writer_open(attachment);
    match existing_publication(writer_open) {
        ExistingPublication::Active => return true,
        ExistingPublication::Closed => return false,
        ExistingPublication::InspectStaged => {}
    }
    let Some(mut entry) = state.take_exact_staged(attachment) else {
        return false;
    };
    let input_closed = S::input_closed(&entry);
    let task_finished = (!input_closed).then(|| S::task_finished(&entry));
    if !staged_publication_ready(input_closed, task_finished) {
        S::abort(entry);
        return false;
    }
    if let Some(activation) = S::take_activation(&mut entry) {
        if recovery_response(S::activate(activation, attachment)).is_none() {
            S::abort(entry);
            return false;
        }
    }
    if let Some(replaced) = state.insert_published(attachment, entry) {
        S::abort(replaced);
    }
    true
}

/// Recheck after the durable publication step has committed.
// formal: core — Carry the exact next fence into recovery only when the increment fits. | operation_commit::rules::operation_last_sequence
pub async fn recover_lost_publication<F>(fence: u64, recover: impl FnOnce(u64) -> F)
where
    F: Future<Output = ()>,
{
    if let Some(next_fence) = operation_last_sequence(fence, 1) {
        recover(next_fence).await;
    }
}

/// Observe the installed handler only for the exact lost publication.
// formal: core — Consult the handler only when both entries are absent at the exact fenced watermark. | live_recovery_selection::publication_lost
pub fn loss_handler<H>(
    published: bool,
    staged: bool,
    authority: (u64, u64),
    watermark: Option<(u64, u64, bool)>,
    read_handler: impl FnOnce() -> Option<H>,
) -> Option<H> {
    publication_lost(published, staged, authority, watermark)
        .then(read_handler)
        .flatten()
}
