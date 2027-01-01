//! Bind the original ingress receipts to the lower stock split.
use super::*;
#[cfg(test)]
use futures_util::StreamExt;
use crate::ingress_budget::{sizing, AdmissionRefusal, AllocationPlan, IngressClass};
use crate::hosted_acp_split::{self, SplitTransport};

pub(in crate::hosted::live::acp) type BridgeSink = hosted_acp_split::BridgeSink<BridgeSocket>;
pub(in crate::hosted::live::acp) type BridgeSource = hosted_acp_split::BridgeSource<BridgeSocket>;

impl BridgeSocket {
    // formal: no decision — Transfer the exact original socket to the lower split owner.
    pub(in crate::hosted::live::acp) fn split(self) -> Result<(BridgeSink, BridgeSource), AdmissionRefusal> {
        hosted_acp_split::split_socket(self)
    }
}

impl SplitTransport for BridgeSocket {
    type Incoming = IncomingFrame;
    type Outgoing = OutgoingFrame;
    type Message = Message;
    type TransportError = Error;
    type Policy = IngressOwnershipPolicy;
    type Scope = IngressWorkScope;
    type AdmissionError = AdmissionRefusal;

    // formal: no decision — Borrow the actual policy only from the admitted socket.
    fn policy(&self) -> Option<&Self::Policy> {
        self.0.policy()
    }

    // formal: blocked — Admit the complete original split allocation before constructing its halves. | Ingress admission | Reserve the exact original layout and retain its receipt. | hosted::live::acp::ingress::socket::split::tests::isolated_split_backing_remains_charged_until_both_halves_are_freed
    fn reserve_split(policy: &Self::Policy) -> Result<Self::Scope, Self::AdmissionError> {
        policy.admit(IngressClass::Data, split_plan()?).map(IngressWorkScope::new)
    }

    // formal: blocked — Prepare the exact frame owner using the actual retained policy. | Ingress frame admission and transport error projection | Keep the original scope and error before the stock split slot is filled. | hosted::live::acp::ingress::socket::split::tests::missing_or_foreign_write_scope_cannot_fill_the_admitted_split_slot
    fn prepare_frame(message: Message, policy: Option<&Self::Policy>) -> Result<Self::Outgoing, Error> {
        OutgoingFrame::prepare(message, policy).map_err(refused_transport)
    }
}

// formal: blocked — Assemble the pinned split backing layout before admission. | Futures BiLock and platform type layout | Charge the socket, atomic pointer, alignment, parked/replacement wakers and shared owner using the original checked allocation plan. | hosted::live::acp::ingress::socket::split::tests::contended_split_waker_allocation_fits_the_pre_admitted_layout
fn split_plan() -> Result<AllocationPlan, AdmissionRefusal> {
    // futures-util 0.3.32 BiLock stores AtomicPtr<Waker> and
    // Option<UnsafeCell<Socket>> in one Arc. Include field/Arc alignment and
    // both a parked Waker box and its overlapping replacement while unlocking.
    // The pinned Tokio/noop waker clone increments a reference without boxing.
    AllocationPlan::checked(
        "bridge socket split",
        &[
            size_of::<Option<std::cell::UnsafeCell<BridgeSocket>>>(),
            size_of::<std::sync::atomic::AtomicPtr<std::task::Waker>>(),
            2 * size_of::<usize>(),
            2 * align_of::<BridgeSocket>(),
            2 * size_of::<std::task::Waker>(),
            sizing::shared_owner_bytes::<()>(),
        ],
    )
}

#[cfg(test)]
#[path = "acp_ingress_split_tests.rs"]
mod tests;
