//! Own the stock split allocation and every queued outgoing frame through drop.
use super::acp_split_policy::split_storage_required;
use futures_util::{stream::{SplitSink, SplitStream}, Sink, Stream, StreamExt};
use std::{pin::Pin, task::{Context, Poll}};

/// The actual socket supplies its original admitted policy, reservation and frame types.
pub trait SplitTransport:
    Stream<Item = Result<Self::Incoming, Self::TransportError>>
    + Sink<Self::Outgoing, Error = Self::TransportError>
    + Unpin
{
    type Incoming;
    type Outgoing: Unpin;
    type Message;
    type TransportError;
    type Policy: Clone + Unpin;
    type Scope: Clone + Unpin;
    type AdmissionError;

    fn policy(&self) -> Option<&Self::Policy>;
    fn reserve_split(policy: &Self::Policy) -> Result<Self::Scope, Self::AdmissionError>;
    fn prepare_frame(message: Self::Message, policy: Option<&Self::Policy>)
        -> Result<Self::Outgoing, Self::TransportError>;
}

pub struct BridgeSink<S: SplitTransport> {
    inner: SplitSink<S, S::Outgoing>,
    policy: Option<S::Policy>,
    // Both halves drop the BiLock before their original custody handle.
    _storage: Option<S::Scope>,
}

pub struct BridgeSource<S: SplitTransport> {
    inner: SplitStream<S>,
    _storage: Option<S::Scope>,
}

// formal: blocked — Admit the stock split backing before either half is published. | Futures BiLock and typed ingress reservation | Select the actual socket policy, retain its original receipt and clone it for both halves. | hosted::acp::ingress::socket::split::tests::split_admission_refuses_before_allocation_and_legacy_keeps_its_existing_behavior
pub fn split_socket<S: SplitTransport>(
    socket: S,
) -> Result<(BridgeSink<S>, BridgeSource<S>), S::AdmissionError> {
    let policy = socket.policy().cloned();
    let storage = if split_storage_required(policy.is_some()) {
        policy.as_ref().map(S::reserve_split).transpose()?
    } else {
        None
    };
    let (sink, source) = StreamExt::split::<S::Outgoing>(socket);
    Ok((
        BridgeSink { inner: sink, policy, _storage: storage.clone() },
        BridgeSource { inner: source, _storage: storage },
    ))
}

impl<S: SplitTransport> Stream for BridgeSource<S> {
    type Item = Result<S::Incoming, S::TransportError>;

    // formal: no decision — Poll the original stream without separating its custody.
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.inner).poll_next(cx)
    }
}

impl<S: SplitTransport> Sink<S::Message> for BridgeSink<S> {
    type Error = S::TransportError;

    // formal: no decision — Poll the original stock sink once.
    fn poll_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Pin::new(&mut self.inner).poll_ready(cx)
    }

    // formal: blocked — Retain the frame owner before the stock split can queue it. | Futures SplitSink and typed frame custody | Prepare the actual message under the retained socket policy before a single start_send. | hosted::acp::ingress::socket::split::tests::cancelled_send_keeps_frame_owned_until_later_flush_and_final_source_drop
    fn start_send(mut self: Pin<&mut Self>, message: S::Message) -> Result<(), Self::Error> {
        let frame = S::prepare_frame(message, self.policy.as_ref())?;
        Pin::new(&mut self.inner).start_send(frame)
    }

    // formal: no decision — Flush the same original sink and preserve its queued ownership.
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    // formal: no decision — Close the same original sink and release through ordinary drop.
    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Pin::new(&mut self.inner).poll_close(cx)
    }
}
