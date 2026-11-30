//! Scoped observations from actual failed receiver negotiations. Never an ACK.
use std::{
    future::Future,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
};

/// Reconstructs a challenge without retaining an endpoint or secret.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetirementReceiver {
    pub runtime: crate::RuntimeHandle,
    pub pod: crate::RetirementPod,
    pub owner: crate::owner_protocol::TransportOwner,
}

tokio::task_local! {
    static OBSERVATION: Mutex<Option<ObservedFailure>>;
    static CAPTURE: (uuid::Uuid, Arc<OnceLock<EligibleReceiverFailure>>);
}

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
    pub fn sealed(&self) -> Option<&EligibleReceiverFailure> {
        self.0.get()
    }
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChallengeRefusal {
    NotFound,
    ServerError,
    Authentication,
    MethodNotAllowed,
}

impl ChallengeRefusal {
    pub(crate) fn from_status(status: http::StatusCode) -> Option<Self> {
        match status {
            http::StatusCode::NOT_FOUND => Some(Self::NotFound),
            http::StatusCode::UNAUTHORIZED | http::StatusCode::FORBIDDEN => {
                Some(Self::Authentication)
            }
            http::StatusCode::METHOD_NOT_ALLOWED => Some(Self::MethodNotAllowed),
            status if status.is_server_error() => Some(Self::ServerError),
            _ => None,
        }
    }
}

pub(crate) fn connection_error(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut current = Some(error);
    while let Some(cause) = current {
        if cause.downcast_ref::<std::io::Error>().is_some_and(|error| {
            matches!(
                error.kind(),
                std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::TimedOut
            )
        }) {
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
    pub fn attempt_id(&self) -> uuid::Uuid {
        self.attempt_id
    }

    pub fn receiver(&self) -> &RetirementReceiver {
        &self.receiver
    }

    pub fn refusal(&self) -> ChallengeRefusal {
        self.refusal
    }
}

pub(crate) fn record(
    refusal: ChallengeRefusal,
    receiver: impl FnOnce() -> Option<RetirementReceiver>,
) {
    let capture = CAPTURE.try_with(Clone::clone).ok();
    if capture.is_none() && OBSERVATION.try_with(|_| ()).is_err() {
        return;
    }
    let receiver = receiver();
    if let (Some((attempt_id, capture)), Some(receiver)) = (capture, receiver.as_ref()) {
        if crate::owner_protocol::current_authority()
            .is_some_and(|authority| authority.is_current() && authority.owner() == receiver.owner)
        {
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
    pub fn into_receiver(self) -> Option<RetirementReceiver> {
        self.receiver
    }
}

pub(crate) fn unavailable_status(status: http::StatusCode) -> bool {
    matches!(
        ChallengeRefusal::from_status(status),
        Some(ChallengeRefusal::NotFound | ChallengeRefusal::ServerError)
    )
}

pub(crate) fn record_status(status: http::StatusCode) {
    if unavailable_status(status) {
        let _ = OBSERVATION.try_with(|slot| {
            *slot.lock().expect("control observation") = Some(ObservedFailure { receiver: None })
        });
    }
}
