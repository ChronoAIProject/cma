//! Delivery of one already-qualified channel-debt effect.

use std::future::Future;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_channel_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ChannelPreparation<Key, Port> {
    MissingProof,
    Unavailable,
    Ready { key: Key, port: Port },
}

// Rule — Missing effect proof takes precedence. A ready delivery retains the exact key and port.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_prepare_rule(key, port, result)))]
pub fn channel_prepare<Key, Port>(
    key: Option<Key>,
    port: Option<Port>,
) -> ChannelPreparation<Key, Port> {
    match (key, port) {
        (None, _) => ChannelPreparation::MissingProof,
        (Some(_), None) => ChannelPreparation::Unavailable,
        (Some(key), Some(port)) => ChannelPreparation::Ready { key, port },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelAttempt {
    Original,
    Requalification,
}

// Rule — Only the requalification attempt asks for fresh authority after a version conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_requalifying_rule(attempt, result)))]
pub fn channel_requalifying(attempt: ChannelAttempt) -> bool {
    matches!(attempt, ChannelAttempt::Requalification)
}

// Rule — Preserve the exact replacement evidence on requalification and suppress it on the original attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_requalified_rule(attempt, evidence, result)))]
pub fn channel_requalified<T>(attempt: ChannelAttempt, evidence: Option<T>) -> Option<T> {
    match attempt {
        ChannelAttempt::Original => None,
        ChannelAttempt::Requalification => evidence,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelFault<E> {
    Retry(E),
    Permanent(E),
    CustodyLost,
    VersionConflict,
    ProofUnavailable,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ChannelReply<T, E> {
    Finish(Result<T, ChannelFault<E>>),
    Requalify,
}

// Rule — Only a version conflict qualifies a second attempt. Every other result is returned exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_first_reply_rule(first, result)))]
pub fn channel_first_reply<T, E>(first: Result<T, ChannelFault<E>>) -> ChannelReply<T, E> {
    match first {
        Err(ChannelFault::VersionConflict) => ChannelReply::Requalify,
        other => ChannelReply::Finish(other),
    }
}

// Rule — A version conflict at completion is unavailable proof; all other results retain their category and data.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_finish_rule(reply, result)))]
pub fn channel_finish<T, E>(reply: Result<T, ChannelFault<E>>) -> Result<T, ChannelFault<E>> {
    match reply {
        Err(ChannelFault::VersionConflict) => Err(ChannelFault::ProofUnavailable),
        other => other,
    }
}

// formal: blocked — Await the original Gateway effect and the exact retry selected by channel_first_reply. | outbox_channel::requalifies_only_after_version_conflict
pub async fn deliver_channel<T, E, F>(
    mut deliver: impl FnMut(ChannelAttempt) -> F,
) -> Result<T, ChannelFault<E>>
where
    F: Future<Output = Result<T, ChannelFault<E>>>,
{
    match channel_first_reply(deliver(ChannelAttempt::Original).await) {
        ChannelReply::Requalify => deliver(ChannelAttempt::Requalification).await,
        ChannelReply::Finish(outcome) => outcome,
    }
}
