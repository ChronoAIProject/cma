//! Retain the exact original socket and frame ownership through the ACP transport.
use super::acp_socket_policy::{outgoing_socket_matches, socket_frame_owned, write_scope_route, WriteScopeRoute};
use futures_util::{Sink, Stream};
use std::{ops::Deref, pin::Pin, task::{Context, Poll}};

pub trait SocketCustody {
    type Message;
    type Frame: Deref<Target = Self::Message> + Unpin;
    type Policy: Unpin;
    type Scope;
    type TransportError;
    type AdmittedError;
    type LegacySocket: Stream<Item = Result<Self::Message, Self::TransportError>>
        + Sink<Self::Message, Error = Self::TransportError> + Unpin;
    type AdmittedSocket: Stream<Item = Result<Self::Frame, Self::AdmittedError>>
        + Sink<Self::Frame, Error = Self::AdmittedError> + Unpin;

    fn current_scope() -> Option<Self::Scope>;
    fn scope_belongs(scope: &Self::Scope, policy: &Self::Policy) -> bool;
    fn own_frame(scope: &Self::Scope, message: Self::Message) -> Self::Frame;
    fn frame_belongs(frame: &Self::Frame, policy: &Self::Policy) -> bool;
    fn refused(reason: &'static str) -> Self::TransportError;
}

pub enum IncomingFrame<A: SocketCustody> {
    Legacy(A::Message),
    Admitted(A::Frame),
}

impl<A: SocketCustody> Deref for IncomingFrame<A> {
    type Target = A::Message;

    // formal: no decision — Borrow the original frame without separating its owner.
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Legacy(message) => message,
            Self::Admitted(message) => message,
        }
    }
}

pub enum OutgoingFrame<A: SocketCustody> {
    Legacy(A::Message),
    Admitted(A::Frame),
}

impl<A: SocketCustody> OutgoingFrame<A> {
    // formal: blocked — Require the exact current write scope for admitted frames. | Typed context storage and allocator | Observe the actual optional policy and scope before using the checked route. | hosted::acp::ingress::socket::split::tests::missing_or_foreign_write_scope_cannot_fill_the_admitted_split_slot
    pub fn prepare(message: A::Message, policy: Option<&A::Policy>) -> Result<Self, &'static str> {
        let Some(policy) = policy else {
            return Ok(Self::Legacy(message));
        };
        let scope = A::current_scope();
        let owned = scope.as_ref().map(|scope| A::scope_belongs(scope, policy));
        match write_scope_route(owned) {
            WriteScopeRoute::Missing => Err("missing_write_scope"),
            WriteScopeRoute::Foreign => Err("foreign_write_root"),
            WriteScopeRoute::Owned => scope.as_ref().map(|scope| Self::Admitted(A::own_frame(scope, message)))
                .ok_or("missing_write_scope"),
        }
    }
}

pub enum BridgeSocket<A: SocketCustody> {
    Legacy(A::LegacySocket),
    Admitted { socket: A::AdmittedSocket, policy: A::Policy },
}

impl<A: SocketCustody> BridgeSocket<A> {
    // formal: no decision — Return only the actual admitted socket policy.
    pub fn policy(&self) -> Option<&A::Policy> {
        match self {
            Self::Legacy(_) => None,
            Self::Admitted { policy, .. } => Some(policy),
        }
    }
}

impl<A: SocketCustody> Stream for BridgeSocket<A> {
    type Item = Result<IncomingFrame<A>, A::TransportError>;

    // formal: blocked — Deliver only actual frames owned by the admitted socket policy. | Futures Stream and typed frame identity | Check the original frame and preserve the original poll, error and EOF results. | hosted::acp::ingress::socket_tests::bridge_consumes_owned_errors_without_second_allocation_or_changed_classification
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let (socket, policy) = match &mut *self {
            Self::Legacy(socket) => {
                return Pin::new(socket).poll_next(cx).map(|next| next.map(|item| item.map(IncomingFrame::Legacy)))
            }
            Self::Admitted { socket, policy } => (socket, policy),
        };
        match Pin::new(socket).poll_next(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Ready(Some(Ok(frame))) if socket_frame_owned(A::frame_belongs(&frame, policy)) =>
                Poll::Ready(Some(Ok(IncomingFrame::Admitted(frame)))),
            Poll::Ready(Some(Ok(_))) => Poll::Ready(Some(Err(A::refused("foreign_frame_root")))),
            Poll::Ready(Some(Err(_))) => Poll::Ready(Some(Err(A::refused("producer_refusal")))),
        }
    }
}

impl<A: SocketCustody> Sink<OutgoingFrame<A>> for BridgeSocket<A> {
    type Error = A::TransportError;

    // formal: no decision — Poll the original socket once, retaining its typed failure mapping.
    fn poll_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        match &mut *self {
            Self::Legacy(socket) => Pin::new(socket).poll_ready(cx),
            Self::Admitted { socket, .. } => Pin::new(socket).poll_ready(cx).map_err(|_| A::refused("producer_refusal")),
        }
    }

    // formal: blocked — Send only the exact matching socket/frame variant and policy. | Futures Sink and typed frame identity | Observe the actual frame route and require its original ingress custody before serving the send. | hosted::acp::ingress::socket::split::tests::missing_or_foreign_write_scope_cannot_fill_the_admitted_split_slot
    fn start_send(mut self: Pin<&mut Self>, message: OutgoingFrame<A>) -> Result<(), Self::Error> {
        match (&mut *self, message) {
            (Self::Legacy(socket), OutgoingFrame::Legacy(message))
                if outgoing_socket_matches(false, false, None) =>
                Pin::new(socket).start_send(message),
            (Self::Admitted { socket, policy }, OutgoingFrame::Admitted(message))
                if outgoing_socket_matches(true, true, Some(A::frame_belongs(&message, policy))) =>
                Pin::new(socket).start_send(message).map_err(|_| A::refused("producer_refusal")),
            _ => Err(A::refused("outgoing_frame_ownership")),
        }
    }

    // formal: no decision — Flush the same socket and retain its typed failure mapping.
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        match &mut *self {
            Self::Legacy(socket) => Pin::new(socket).poll_flush(cx),
            Self::Admitted { socket, .. } => Pin::new(socket).poll_flush(cx).map_err(|_| A::refused("producer_refusal")),
        }
    }

    // formal: no decision — Close the same socket and retain its typed failure mapping.
    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        match &mut *self {
            Self::Legacy(socket) => Pin::new(socket).poll_close(cx),
            Self::Admitted { socket, .. } => Pin::new(socket).poll_close(cx).map_err(|_| A::refused("producer_refusal")),
        }
    }
}
