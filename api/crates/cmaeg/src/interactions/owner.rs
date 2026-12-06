//! A named card retains its original conversation and exact provider binding.
//! Callback dispatch uses that immutable owner; it never re-routes or fans out.
use super::{Card, Error};
use crate::channels::resolver::ResolvedChannel;
use cmaeg_core::{
    activity::Activity,
    routing::{Resolution, RouteInput},
    seal::EventRefPayload,
};

pub use cmaeg_execution::delivery::interactions::owner::CallbackOwner;
pub(crate) use cmaeg_execution::delivery::interactions::owner::DispatchOwner;
use cmaeg_execution::delivery::interactions::owner::{
    reply_matches, valid as valid_owner, OwnerCard,
};

pub(crate) fn eligible(
    channel: &ResolvedChannel,
    event: &EventRefPayload,
    activity: &Activity,
) -> bool {
    event.lineage.is_none()
        && reply_matches(event, activity)
        && channel
            .consumer(event.consumer.as_ref())
            .is_some_and(|c| !c.pending && c.credential.is_some())
}

pub(super) fn prepare(
    channel: &ResolvedChannel,
    event: &EventRefPayload,
    activity: &Activity,
) -> Result<Option<CallbackOwner>, Error> {
    let Some(id) = &event.consumer else {
        return Ok(None);
    };
    // A hand-off has no persisted original human callback audience in this
    // protocol. A publishing agent's identity cannot substitute for one.
    if !eligible(channel, event, activity) {
        return Err(Error::Denied);
    }
    let consumer = channel
        .consumer(Some(id))
        .filter(|c| !c.pending && c.credential.is_some())
        .ok_or(Error::Denied)?;
    let empty = Default::default();
    let input = RouteInput {
        activity,
        chat_source: channel.definition.source_of(&activity.source),
        card_consumer: Some(Some(id)),
        published: None,
        non_human_providers: &empty,
        attributes_signed: true,
    };
    let Resolution::Routed(decision) =
        cmaeg_core::routing::resolve(&channel.definition, &input, true)
            .map_err(|_| Error::Denied)?
    else {
        return Err(Error::Denied);
    };
    Ok(Some(CallbackOwner {
        consumer: id.clone(),
        provider: consumer.provider.clone(),
        conversation_id: event.conversation_id.clone(),
        partition_key: event.partition_key.clone(),
        routing: decision.routing,
        source: activity.source.clone(),
    }))
}

pub(super) fn valid(card: &Card) -> bool {
    valid_owner(OwnerCard {
        consumer: card.consumer.as_ref(),
        callback_owner: card.callback_owner.as_ref(),
    })
}

/// Before consuming, verify today's owner still denotes the same binding.
/// A credential rotation is allowed; removal, pending state or rebinding is not.
pub(super) fn current(card: &Card, channel: &ResolvedChannel) -> bool {
    match (&card.consumer, &card.callback_owner) {
        (None, None) => true,
        (Some(id), Some(owner)) if id == &owner.consumer => {
            channel.consumer(Some(id)).is_some_and(|current| {
                !current.pending
                    && current.credential.is_some()
                    && current.provider == &owner.provider
            })
        }
        // Legacy named cards never had executable callback ownership.
        _ => false,
    }
}

pub(super) fn admitted(card: &Card, channel: &ResolvedChannel, activity: &Activity) -> bool {
    current(card, channel)
        && card
            .callback_owner
            .as_ref()
            .is_none_or(|owner| owner.source == activity.source)
}
