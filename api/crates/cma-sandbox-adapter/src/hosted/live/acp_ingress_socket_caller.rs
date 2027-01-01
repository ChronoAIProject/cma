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

    fn current_scope() -> Option<Self::Scope> {
        IngressWorkScope::current()
    }
    fn scope_belongs(scope: &Self::Scope, policy: &Self::Policy) -> bool {
        scope.belongs_to(policy)
    }
    fn own_frame(scope: &Self::Scope, message: Message) -> Self::Frame {
        scope.initialize(|| message)
    }
    fn frame_belongs(frame: &Self::Frame, policy: &Self::Policy) -> bool {
        frame.belongs_to(policy)
    }
    fn refused(reason: &'static str) -> Error {
        refused_transport(reason)
    }
}

// Preserve the original socket layout when the stock split computes its backing.
#[repr(transparent)]
pub(in crate::hosted::live::acp) struct BridgeSocket(socket_owner::BridgeSocket<Custody>);

pub(in crate::hosted::live::acp) fn legacy(socket: crate::hosted::live::acp::Socket) -> BridgeSocket {
    BridgeSocket(socket_owner::BridgeSocket::Legacy(socket))
}

pub(in crate::hosted::live::acp) fn admitted(
    socket: OwnedSocket,
    policy: IngressOwnershipPolicy,
) -> BridgeSocket {
    BridgeSocket(socket_owner::BridgeSocket::Admitted { socket, policy })
}

fn refused_transport(reason: &'static str) -> Error {
    tracing::debug!(reason, "admitted conversation transport refused progress");
    // A custom io::Error boxes its diagnostic before any operation scope exists.
    // Keep the same IO kind and emit only a static reason at this boundary.
    Error::Io(std::io::ErrorKind::Other.into())
}


impl Stream for BridgeSocket {
    type Item = Result<IncomingFrame, Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.0).poll_next(cx)
    }
}

impl Sink<OutgoingFrame> for BridgeSocket {
    type Error = Error;

    fn poll_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        Pin::new(&mut self.0).poll_ready(cx)
    }
    fn start_send(mut self: Pin<&mut Self>, frame: OutgoingFrame) -> Result<(), Error> {
        Pin::new(&mut self.0).start_send(frame)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        Pin::new(&mut self.0).poll_close(cx)
    }
}
