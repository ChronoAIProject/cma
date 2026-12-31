//! Run channel delivery against the recorded debt's effect and custody ports.

use crate::outbox_channel::{
    channel_finish, channel_prepare, deliver_channel, ChannelAttempt, ChannelFault,
    ChannelPreparation,
};

#[async_trait::async_trait]
pub trait ChannelDeliveryPort: Sync {
    type Key: Send + Sync;
    type Qualified: Send + Sync;
    type Prepared<'a>: Send + Sync
    where
        Self: 'a;
    type Failure: Send;

    fn is_current(&self) -> bool;

    async fn qualify(
        &self,
        attempt: ChannelAttempt,
    ) -> Result<Self::Qualified, ChannelFault<Self::Failure>>;

    fn prepare<'a>(
        &'a self,
        qualified: &'a Self::Qualified,
        attempt: ChannelAttempt,
    ) -> Self::Prepared<'a>;

    async fn send<'a>(
        &'a self,
        key: &'a Self::Key,
        prepared: Self::Prepared<'a>,
    ) -> Result<String, ChannelFault<Self::Failure>>;
}

// formal: blocked — Run the original custody checks, qualification and Gateway effect. channel_prepare and channel_finish select the original refusals. | outbox_channel::delivery_keeps_custody_and_retries_only_the_conflicted_effect
pub async fn deliver_channels<P: ChannelDeliveryPort>(
    key: Option<P::Key>,
    port: Option<&P>,
) -> Result<String, ChannelFault<P::Failure>> {
    let (key, port) = match channel_prepare(key, port) {
        ChannelPreparation::Ready { key, port } => (key, port),
        ChannelPreparation::MissingProof => return Err(ChannelFault::ProofUnavailable),
        ChannelPreparation::Unavailable => return Err(ChannelFault::Unavailable),
    };
    let key = &key;
    channel_finish(deliver_channel(|attempt| perform_attempt(port, key, attempt)).await)
}

// formal: blocked — Recheck the live claim before qualifying and after projecting the original target evidence, then await the Gateway write. | outbox_channel::delivery_keeps_custody_and_retries_only_the_conflicted_effect
async fn perform_attempt<P: ChannelDeliveryPort>(
    port: &P,
    key: &P::Key,
    attempt: ChannelAttempt,
) -> Result<String, ChannelFault<P::Failure>> {
    if !port.is_current() {
        return Err(ChannelFault::CustodyLost);
    }
    let qualified = port.qualify(attempt).await?;
    let prepared = port.prepare(&qualified, attempt);
    if !port.is_current() {
        return Err(ChannelFault::CustodyLost);
    }
    port.send(key, prepared).await
}
