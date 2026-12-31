use cma_sandbox_ops::outbox_channel::*;
use vstd::prelude::*;

verus! {

pub fn check_channel_prepare_rule(key: u8, port: u8) {
    let missing = channel_prepare(None::<u8>, Some(port));
    assert(missing is MissingProof); // checks channel_prepare_rule with outbox_channel_client::check_channel_prepare_rule in outbox_channel::channel_routes_preserve_exact_inputs
    let unavailable = channel_prepare(Some(key), None::<u8>);
    assert(unavailable is Unavailable);
    let ready = channel_prepare(Some(key), Some(port));
    assert(match ready {
        ChannelPreparation::Ready { key: original, port: bound } => original == key && bound == port,
        _ => false,
    });
}

pub fn check_channel_requalifying_rule() {
    let original = channel_requalifying(ChannelAttempt::Original);
    assert(!original); // checks channel_requalifying_rule with outbox_channel_client::check_channel_requalifying_rule in outbox_channel::channel_routes_preserve_exact_inputs
    let replacement = channel_requalifying(ChannelAttempt::Requalification);
    assert(replacement);
}

pub fn check_channel_requalified_rule(evidence: u8) {
    let original = channel_requalified(ChannelAttempt::Original, Some(evidence));
    assert(original is None); // checks channel_requalified_rule with outbox_channel_client::check_channel_requalified_rule in outbox_channel::channel_routes_preserve_exact_inputs
    let replacement = channel_requalified(ChannelAttempt::Requalification, Some(evidence));
    assert(replacement == Some(evidence));
    let absent = channel_requalified::<u8>(ChannelAttempt::Requalification, None);
    assert(absent is None);
}

pub fn check_channel_first_reply_rule(value: u8, error: u8) {
    let conflict = channel_first_reply::<u8, u8>(Err(ChannelFault::VersionConflict));
    assert(conflict is Requalify); // checks channel_first_reply_rule with outbox_channel_client::check_channel_first_reply_rule in outbox_channel::requalifies_only_after_version_conflict
    let success = channel_first_reply::<u8, u8>(Ok(value));
    assert(match success { ChannelReply::Finish(Ok(payload)) => payload == value, _ => false });
    let refused = channel_first_reply::<u8, u8>(Err(ChannelFault::Permanent(error)));
    assert(match refused {
        ChannelReply::Finish(Err(ChannelFault::Permanent(payload))) => payload == error,
        _ => false,
    });
}

pub fn check_channel_finish_rule(value: u8, error: u8) {
    let conflict = channel_finish::<u8, u8>(Err(ChannelFault::VersionConflict));
    assert(conflict == Err(ChannelFault::ProofUnavailable)); // checks channel_finish_rule with outbox_channel_client::check_channel_finish_rule in outbox_channel::channel_routes_preserve_exact_inputs
    let success = channel_finish::<u8, u8>(Ok(value));
    assert(success == Ok(value));
    let refused = channel_finish::<u8, u8>(Err(ChannelFault::Permanent(error)));
    assert(refused == Err(ChannelFault::Permanent(error)));
}

}
