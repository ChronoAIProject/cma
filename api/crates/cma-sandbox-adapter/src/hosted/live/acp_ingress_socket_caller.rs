//! Adapt legacy and admitted sockets to the Bridge transport boundary.

use crate::ingress_budget::{
    AdmittedSocket, IngressOwnershipPolicy, IngressWorkScope, SharedOwned,
};
use futures_util::{Sink, Stream};
use crate::hosted_acp_socket as socket_owner;
use std::{
    pin::Pin,
    task::{Context, Poll},
};
use tokio_tungstenite::tungstenite::{Error, Message};

#[path = "acp_ingress_split_caller.rs"]
mod split;
pub(in crate::hosted::live::acp) use split::{BridgeSink, BridgeSource};

pub(in crate::hosted::live::acp) struct Custody;

pub(in crate::hosted::live::acp) type IncomingFrame = socket_owner::IncomingFrame<Custody>;
pub(in crate::hosted::live::acp) type OutgoingFrame = socket_owner::OutgoingFrame<Custody>;
pub(in crate::hosted::live::acp) type OwnedSocket = Box<dyn AdmittedSocket<Message>>;

impl socket_owner::SocketCustody for Custody {
    type Message = Message;
    type Frame = SharedOwned<Message>;
    type Policy = IngressOwnershipPolicy;
    type Scope = IngressWorkScope;
    type TransportError = Error;
    type AdmittedError = crate::ingress_budget::AdmittedError;
    type LegacySocket = crate::hosted::live::acp::Socket;
    type AdmittedSocket = OwnedSocket;

    // formal: blocked — Borrow the active task-local owner. | Tokio task-local scope | Use the current scope without manufacturing an owner. | hosted::live::acp::ingress::socket::split::tests::missing_or_foreign_write_scope_cannot_fill_the_admitted_split_slot
    fn current_scope() -> Option<Self::Scope> {
        IngressWorkScope::current()
    }
    // formal: no decision — Forward the actual scope and policy to the original ownership predicate.
    fn scope_belongs(scope: &Self::Scope, policy: &Self::Policy) -> bool {
        scope.belongs_to(policy)
    }
    // formal: blocked — Initialize the message within its actual retained scope. | Reference-counted ingress allocation | Use the supplied scope before constructing the shared frame. | hosted::live::acp::ingress::socket::split::tests::missing_or_foreign_write_scope_cannot_fill_the_admitted_split_slot
    fn own_frame(scope: &Self::Scope, message: Message) -> Self::Frame {
        scope.initialize(|| message)
    }
    // formal: no decision — Forward the actual frame and policy to the original ownership predicate.
    fn frame_belongs(frame: &Self::Frame, policy: &Self::Policy) -> bool {
        frame.belongs_to(policy)
    }
    // formal: no decision — Forward the original fixed transport refusal.
    fn refused(reason: &'static str) -> Error {
        refused_transport(reason)
    }
}

// Preserve the original socket layout when the stock split computes its backing.
#[repr(transparent)]
pub(in crate::hosted::live::acp) struct BridgeSocket(socket_owner::BridgeSocket<Custody>);

// formal: no decision — Wrap the supplied legacy socket without changing its type or ownership.
pub(in crate::hosted::live::acp) fn legacy(socket: crate::hosted::live::acp::Socket) -> BridgeSocket {
    BridgeSocket(socket_owner::BridgeSocket::Legacy(socket))
}

// formal: no decision — Wrap the supplied admitted socket with the same policy.
pub(in crate::hosted::live::acp) fn admitted(
    socket: OwnedSocket,
    policy: IngressOwnershipPolicy,
) -> BridgeSocket {
    BridgeSocket(socket_owner::BridgeSocket::Admitted { socket, policy })
}

// formal: blocked — Emit the fixed diagnostic and preserve the original IO error kind. | Tracing and Tungstenite IO error | Return a static Other error without boxing an extra diagnostic. | hosted::live::acp::ingress::socket_tests::bridge_consumes_owned_errors_without_second_allocation_or_changed_classification
fn refused_transport(reason: &'static str) -> Error {
    tracing::debug!(reason, "admitted conversation transport refused progress");
    // A custom io::Error boxes its diagnostic before any operation scope exists.
    // Keep the same IO kind and emit only a static reason at this boundary.
    Error::Io(std::io::ErrorKind::Other.into())
}


impl Stream for BridgeSocket {
    type Item = Result<IncomingFrame, Error>;

    // formal: no decision — Poll the same lower socket with its original context.
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.0).poll_next(cx)
    }
}

impl Sink<OutgoingFrame> for BridgeSocket {
    type Error = Error;

    // formal: no decision — Poll readiness of the same lower socket.
    fn poll_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        Pin::new(&mut self.0).poll_ready(cx)
    }
    // formal: no decision — Forward the original owned frame to the lower socket.
    fn start_send(mut self: Pin<&mut Self>, frame: OutgoingFrame) -> Result<(), Error> {
        Pin::new(&mut self.0).start_send(frame)
    }
    // formal: no decision — Flush the same lower socket with its original context.
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    // formal: no decision — Close the same lower socket with its original context.
    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        Pin::new(&mut self.0).poll_close(cx)
    }
}
