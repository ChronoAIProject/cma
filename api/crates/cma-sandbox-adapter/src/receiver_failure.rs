//! Scoped observations from actual failed receiver negotiations. Never an ACK.
use crate::receiver_failure_rules::{
    CaptureRoutes, ConnectionObservation, capture_authority_current, capture_routes,
    receiver_connection_lost,
};
use std::{
    future::Future,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

pub use cma_sandbox_contract::runtime_retirement::{ChallengeRefusal, RetirementReceiver};
use cma_sandbox_contract::{
    receiver_failure::retirement_capture_matches_owner,
    runtime_retirement::retirement_challenge_unavailable,
};

tokio::task_local! {
    static OBSERVATION: Mutex<Option<ObservedFailure>>;
    static CAPTURE: (uuid::Uuid, Arc<OnceLock<EligibleReceiverFailure>>);
}

// formal: blocked — Scope one failure observation and return the exact completed result. | Tokio task local and mutex | Return the original future result and take exactly the recorded value inside its scope. | receiver_failure::tests::receiver_failure_capture_preserves_exact_authority_and_first_observation
pub async fn observe<T>(future: impl Future<Output = T>) -> (T, Option<ObservedFailure>) {
    OBSERVATION
        .scope(Mutex::new(None), async move {
            let result = future.await;
            let observation =
                OBSERVATION.with(|slot| slot.lock().expect("receiver observation").take());
            (result, observation)
        })
        .await
}

/// A single attempt's observation, retained by the caller outside the scoped future.
pub struct ReceiverFailureCapture(Arc<OnceLock<EligibleReceiverFailure>>);

impl ReceiverFailureCapture {
    // formal: blocked — Borrow the first eligible observed exchange. | OnceLock | No receipt exists before an eligible published refusal. | receiver_failure::tests::receiver_failure_capture_preserves_exact_authority_and_first_observation
    pub fn sealed(&self) -> Option<&EligibleReceiverFailure> {
        self.0.get()
    }
}

// formal: blocked — Allocate the original process-local capture attempt identity. | AtomicU64, process ID and UUID dependency | Begin a capture on the same attempt future. | receiver_failure::tests::receiver_failure_capture_preserves_exact_authority_and_first_observation
pub fn capture<F: Future>(attempt: F) -> (ReceiverFailureCapture, impl Future<Output = F::Output>) {
    static LOCAL_CAPTURE: AtomicU64 = AtomicU64::new(0);
    let ordinal = LOCAL_CAPTURE.fetch_add(1, Ordering::Relaxed);
    let name = format!(
        "cma-local-receiver-capture:{}:{ordinal}",
        std::process::id()
    );
    capture_attempt(
        uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, name.as_bytes()),
        attempt,
    )
}

/// Bind the sealed result to the immutable attempt supplied at admission.
// formal: blocked — Own one sealed receipt slot for the exact supplied attempt. | Tokio task local and OnceLock | Keep the local writer and returned reader on the same slot. | receiver_failure::tests::receiver_failure_capture_preserves_exact_authority_and_first_observation
pub fn capture_attempt<F: Future>(
    attempt_id: uuid::Uuid,
    attempt: F,
) -> (ReceiverFailureCapture, impl Future<Output = F::Output>) {
    let slot = Arc::new(OnceLock::new());
    (
        ReceiverFailureCapture(slot.clone()),
        CAPTURE.scope((attempt_id, slot), attempt),
    )
}

// formal: blocked — Walk the original source chain and use only the checked transport loss kinds. | std::error::Error downcast and source | Evaluate each actual io::ErrorKind and stop at the first match. | receiver_failure::tests::receiver_connection_scan_checks_exact_io_kinds_and_actual_sources
pub(crate) fn connection_error(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut current = Some(error);
    while let Some(cause) = current {
        let observed = match cause
            .downcast_ref::<std::io::Error>()
            .map(std::io::Error::kind)
        {
            Some(std::io::ErrorKind::ConnectionRefused) => ConnectionObservation::Refused,
            Some(std::io::ErrorKind::ConnectionReset) => ConnectionObservation::Reset,
            Some(std::io::ErrorKind::TimedOut) => ConnectionObservation::Timeout,
            _ => ConnectionObservation::Other,
        };
        if receiver_connection_lost(observed) {
            return true;
        }
        current = cause.source();
    }
    false
}

/// Sealed only by an owned challenge exchange with an exact native receiver.
pub struct EligibleReceiverFailure {
    attempt_id: uuid::Uuid,
    receiver: RetirementReceiver,
    refusal: ChallengeRefusal,
}

impl EligibleReceiverFailure {
    // formal: no decision — Return the original capture attempt.
    pub fn attempt_id(&self) -> uuid::Uuid {
        self.attempt_id
    }

    // formal: no decision — Borrow the original observed receiver.
    pub fn receiver(&self) -> &RetirementReceiver {
        &self.receiver
    }

    // formal: no decision — Return the exact recorded refusal.
    pub fn refusal(&self) -> ChallengeRefusal {
        self.refusal
    }
}

// formal: blocked — Record the same failed receiver only in the live capture or observation. | Tokio task locals, OnceLock and authority trait | Check scope before evaluating the receiver; require the exact current owner before sealing the first exchange. | receiver_failure::tests::receiver_failure_capture_preserves_exact_authority_and_first_observation
pub(crate) fn record(
    refusal: ChallengeRefusal,
    receiver: impl FnOnce() -> Option<RetirementReceiver>,
) {
    let capture = CAPTURE.try_with(Clone::clone).ok();
    let observing = OBSERVATION.try_with(|_| ()).is_ok();
    let capturing = capture.is_some();
    if !capture_routes(CaptureRoutes {
        capturing,
        observing,
    }) {
        return;
    }
    let receiver = receiver();
    if let (Some((attempt_id, capture)), Some(receiver)) = (capture, receiver.as_ref()) {
        if crate::owner_protocol::current_authority().is_some_and(|authority| {
            if !capture_authority_current(authority.is_current()) {
                return false;
            }
            let active = authority.owner();
            let observed = &receiver.owner;
            retirement_capture_matches_owner(
                (
                    active.protocol,
                    &active.agent_id,
                    &active.instance_id,
                    active.epoch,
                ),
                (
                    observed.protocol,
                    &observed.agent_id,
                    &observed.instance_id,
                    observed.epoch,
                ),
            )
        }) {
            // The first eligible exchange owns this attempt's single slot.
            let _ = capture.set(EligibleReceiverFailure {
                attempt_id,
                receiver: receiver.clone(),
                refusal,
            });
        }
    }
    let _ = OBSERVATION.try_with(|slot| {
        *slot.lock().expect("receiver observation") = Some(ObservedFailure { receiver });
    });
}

/// A typed failure of the attempted control exchange; it never proves absence.
pub struct ObservedFailure {
    receiver: Option<RetirementReceiver>,
}
impl ObservedFailure {
    // formal: no decision — Return the original optional receiver.
    pub fn into_receiver(self) -> Option<RetirementReceiver> {
        self.receiver
    }
}

// formal: core — Classify the original observed HTTP status. | cma_sandbox_contract::runtime_retirement::retirement_challenge_unavailable
pub(crate) fn unavailable_status(status: http::StatusCode) -> bool {
    retirement_challenge_unavailable(status.as_u16())
}

// formal: blocked — Send the checked unavailability evidence to the original observation scope. | HTTP StatusCode, Tokio and mutex | Publish only the original scope observation with no receiver. | receiver_failure::tests::receiver_failure_capture_preserves_exact_authority_and_first_observation
pub(crate) fn record_status(status: http::StatusCode) {
    if unavailable_status(status) {
        let _ = OBSERVATION.try_with(|slot| {
            *slot.lock().expect("control observation") = Some(ObservedFailure { receiver: None })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::owner_protocol::{TransportAuthority, scope, test_support::TestAuthority};
    use cma_sandbox_contract::runtime_retirement::RetirementPod;
    use std::{
        cell::Cell,
        io::{Error, ErrorKind},
    };

    #[test]
    fn receiver_connection_scan_checks_exact_io_kinds_and_actual_sources() {
        for kind in [
            ErrorKind::ConnectionRefused,
            ErrorKind::ConnectionReset,
            ErrorKind::TimedOut,
        ] {
            assert!(connection_error(&Error::from(kind)));
        }
        for kind in [
            ErrorKind::ConnectionAborted,
            ErrorKind::BrokenPipe,
            ErrorKind::Other,
        ] {
            assert!(!connection_error(&Error::from(kind)));
        }
        #[derive(Debug, thiserror::Error)]
        #[error("outer fixture error")]
        struct Outer(#[source] Error);
        assert!(connection_error(&Outer(Error::from(
            ErrorKind::ConnectionReset
        ))));
        assert!(!connection_error(&Outer(Error::from(ErrorKind::Other))));
    }

    #[tokio::test]
    async fn receiver_failure_capture_preserves_exact_authority_and_first_observation() {
        let original = TestAuthority::new(5);
        let replacement = TestAuthority::new(6);
        let receiver = RetirementReceiver {
            runtime: cma_runtime_wire::runtime::RuntimeHandle::new("fixture"),
            pod: RetirementPod::by_uid("first".into()),
            owner: original.owner.clone(),
        };
        let second = RetirementReceiver {
            pod: RetirementPod::by_uid("second".into()),
            ..receiver.clone()
        };
        let calls = Cell::new(0);
        record(ChallengeRefusal::NotFound, || {
            calls.set(calls.get() + 1);
            Some(receiver.clone())
        });
        assert_eq!(calls.get(), 0);

        let (_, observed) = observe(async {
            record(ChallengeRefusal::NotFound, || {
                calls.set(calls.get() + 1);
                Some(receiver.clone())
            });
        })
        .await;
        assert_eq!(calls.get(), 1);
        assert_eq!(observed.unwrap().into_receiver(), Some(receiver.clone()));

        let revoked = TestAuthority::new(5);
        revoked.revoke();
        let (revoked_capture, attempt) = capture_attempt(uuid::Uuid::from_u128(30), async {
            scope(revoked, async {
                record(ChallengeRefusal::NotFound, || Some(receiver.clone()));
            })
            .await;
        });
        attempt.await;
        assert!(revoked_capture.sealed().is_none());

        let attempt_id = uuid::Uuid::from_u128(31);
        let (capture, attempt) = capture_attempt(
            attempt_id,
            observe(async {
                scope(replacement, async {
                    record(ChallengeRefusal::NotFound, || Some(receiver.clone()));
                })
                .await;
                scope(original, async {
                    record(ChallengeRefusal::ServerError, || Some(receiver.clone()));
                    record(ChallengeRefusal::NotFound, || Some(second.clone()));
                })
                .await;
                7
            }),
        );
        assert!(capture.sealed().is_none());
        let (result, latest) = attempt.await;
        assert_eq!(result, 7);
        assert_eq!(latest.unwrap().into_receiver(), Some(second));
        let first = capture.sealed().unwrap();
        assert_eq!(first.attempt_id(), attempt_id);
        assert_eq!(first.receiver(), &receiver);
        assert_eq!(first.refusal(), ChallengeRefusal::ServerError);

        let (scoped, status) = observe(async {
            record_status(http::StatusCode::CONFLICT);
            11
        })
        .await;
        assert_eq!(scoped, 11);
        assert!(status.is_none());
        let (_, unavailable) = observe(async {
            record_status(http::StatusCode::SERVICE_UNAVAILABLE);
        })
        .await;
        assert!(unavailable.unwrap().into_receiver().is_none());

        let (synthetic, result) = super::capture(async { 13 });
        assert_eq!(result.await, 13);
        assert!(synthetic.sealed().is_none());
    }
}
