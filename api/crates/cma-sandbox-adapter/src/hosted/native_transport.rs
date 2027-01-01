//! Per-request observations during native HTTP transport.

use std::sync::Arc;

use cma_sandbox_contract::receiver_settlement::ReceiverSettlementFailure as SettlementFailure;

use super::native_http_observation_policy::{
    native_connection_failed, native_wait_observed, observed_native_status,
};

// Observations stay with the waiting caller even when a body read is cancelled.
// Other native HTTP users retain the same request and error contract.
#[derive(Default)]
pub struct NativeHttpObservation {
    status: std::sync::atomic::AtomicU16,
    oversized: std::sync::atomic::AtomicBool,
    connection_failure: std::sync::atomic::AtomicBool,
    request_started: std::sync::atomic::AtomicBool,
    settlement_origin: std::sync::Mutex<Option<SettlementFailure>>,
}

tokio::task_local! {
    static HTTP_OBSERVATION: Arc<NativeHttpObservation>;
}

impl NativeHttpObservation {
    // formal: blocked — Read the atomic status and project the original optional value. | Rust atomic acquire | Keep the original per-request observation and order. | native_http_observation::observation_stays_with_the_active_request
    pub fn status(&self) -> Option<u16> {
        let status = self.status.load(std::sync::atomic::Ordering::Acquire);
        observed_native_status(status)
    }

    // formal: blocked — Publish the observed HTTP status to the current request only. | Tokio task-local and atomic release | Keep the original per-request observation and order. | native_http_observation::observation_stays_with_the_active_request
    pub fn record_status(&self, status: u16) {
        self.status
            .store(status, std::sync::atomic::Ordering::Release);
    }

    // formal: blocked — Reset the original status, origin and three flags. | Rust atomics and mutex | Keep the original per-request observation and order. | native_http_observation::observation_stays_with_the_active_request
    pub fn clear(&self) {
        self.status.store(0, std::sync::atomic::Ordering::Release);
        *self.settlement_origin.lock().unwrap() = None;
        self.oversized
            .store(false, std::sync::atomic::Ordering::Release);
        self.connection_failure
            .store(false, std::sync::atomic::Ordering::Release);
        self.request_started
            .store(false, std::sync::atomic::Ordering::Release);
    }

    // formal: blocked — Publish the original send-start bit to this request. | Tokio task-local and atomic release | Keep the original per-request observation and order. | native_http_observation::observation_stays_with_the_active_request
    pub fn record_request_started(&self) {
        self.request_started
            .store(true, std::sync::atomic::Ordering::Release);
    }

    // formal: blocked — Read the original send-start bit. | Rust atomic acquire | Keep the original per-request observation and order. | native_http_observation::observation_stays_with_the_active_request
    pub fn request_started(&self) -> bool {
        self.request_started
            .load(std::sync::atomic::Ordering::Acquire)
    }

    // formal: blocked — Read the original connection failure bit. | Rust atomic acquire | Keep the original per-request observation and order. | native_http_observation::observation_stays_with_the_active_request
    pub fn connection_failed(&self) -> bool {
        self.connection_failure
            .load(std::sync::atomic::Ordering::Acquire)
    }

    // formal: blocked — Read the original body limit refusal bit. | Rust atomic acquire | Keep the original per-request observation and order. | native_http_observation::observation_stays_with_the_active_request
    pub fn oversized(&self) -> bool {
        self.oversized.load(std::sync::atomic::Ordering::Acquire)
    }

    // formal: blocked — Scope the caller's observation to the original future. | Tokio task-local scope | Keep the original per-request observation and order. | native_http_observation::observation_stays_with_the_active_request
    pub async fn observe<F: std::future::Future>(self: &Arc<Self>, operation: F) -> F::Output {
        HTTP_OBSERVATION.scope(self.clone(), operation).await
    }

    // formal: blocked — Apply the observation update to the current request, when present. | Tokio task-local lookup | Preserve the original no-scope behavior and never retain the borrowed observation. | native_http_observation::observation_stays_with_the_active_request
    pub fn with_active(update: impl FnOnce(&Self)) {
        let _ = HTTP_OBSERVATION.try_with(|observation| update(observation));
    }

    // formal: blocked — Read the last original settlement origin. | Rust mutex | Keep the original per-request observation and order. | native_http_observation::observation_stays_with_the_active_request
    pub fn settlement_origin(&self) -> Option<SettlementFailure> {
        *self.settlement_origin.lock().unwrap()
    }

    // formal: blocked — Publish the exact settlement origin to this request. | Tokio task-local and Rust mutex | Keep the original per-request observation and order. | native_http_observation::observation_stays_with_the_active_request
    pub fn record_origin(origin: SettlementFailure) {
        Self::with_active(|observation| {
            *observation.settlement_origin.lock().unwrap() = Some(origin);
        });
    }

    // formal: blocked — Record only an actual connection failure or timeout on the current request. | Tokio task-local and atomic update | Apply native_connection_failed to both observed flags before recording the bit. | native_http_observation::observation_stays_with_the_active_request
    pub fn record_active_connection_failure(connection: bool, timed_out: bool) {
        if native_connection_failed(connection, timed_out) {
            Self::with_active(Self::record_connection_failure);
        }
    }

    // formal: blocked — Publish the original connection failure bit on the supplied observation. | Rust atomic release | Keep the original evidence attached to this request. | native_http_observation::observation_stays_with_the_active_request
    pub fn record_connection_failure(&self) {
        self.connection_failure
            .store(true, std::sync::atomic::Ordering::Release);
    }

    // formal: blocked — Publish the original body limit refusal to this request. | Tokio task-local and atomic release | Keep the original per-request observation and order. | native_http_observation::observation_stays_with_the_active_request
    pub fn record_oversized() {
        Self::with_active(|observation| {
            observation
                .oversized
                .store(true, std::sync::atomic::Ordering::Release);
        });
    }
}

// A warm stream can outlive Pod ownership while any admission step waits.
// formal: blocked — Preserve whether the original operation ever waited. | Future poll | Keep the sticky admission observation while forwarding the original future output. | native_http_observation::wait_observation_is_sticky
pub async fn track_wait<F: std::future::Future>(future: F, queued: &mut bool) -> F::Output {
    tokio::pin!(future);
    std::future::poll_fn(|cx| {
        let result = future.as_mut().poll(cx);
        *queued = native_wait_observed(*queued, result.is_pending());
        result
    })
    .await
}

use cma_sandbox_contract::receiver_settlement::{
    hyper_observation, io_failure, kube_observation, IoObservation, KubeObservation,
};

// formal: core — Give the exact Hyper observations to the checked precedence and defer source-chain classification until it asks. | cma_sandbox_contract::receiver_settlement::hyper_observation
pub fn hyper_failure(error: &hyper::Error) -> SettlementFailure {
    hyper_observation(
        error.is_parse(),
        error.is_user(),
        error.is_timeout(),
        error.is_closed(),
        error.is_incomplete_message(),
    )
    .unwrap_or_else(|| transport_failure(error))
}

// formal: blocked — Read the original source chain and return its first classified I/O failure. | std Error projection | Supply each foreign I/O tag to cma_sandbox_contract::receiver_settlement::io_failure. | receiver_settlement::tests::unreachable_network_and_host_are_transient_but_unclassified_io_is_terminal
pub fn transport_failure(
    error: &(dyn std::error::Error + 'static),
) -> SettlementFailure {
    use std::io::ErrorKind;

    let mut cause = Some(error);
    while let Some(error) = cause {
        if let Some(error) = error.downcast_ref::<std::io::Error>() {
            let observed = match error.kind() {
                ErrorKind::TimedOut => IoObservation::Timeout,
                ErrorKind::ConnectionRefused => IoObservation::Refused,
                ErrorKind::ConnectionReset => IoObservation::Reset,
                ErrorKind::ConnectionAborted => IoObservation::Aborted,
                ErrorKind::NetworkUnreachable => IoObservation::NetworkUnreachable,
                ErrorKind::HostUnreachable => IoObservation::HostUnreachable,
                ErrorKind::BrokenPipe => IoObservation::BrokenPipe,
                ErrorKind::UnexpectedEof => IoObservation::UnexpectedEof,
                _ => IoObservation::Other,
            };
            if let Some(failure) = io_failure(observed) {
                return failure;
            }
        }
        cause = error.source();
    }
    SettlementFailure::Unclassified
}

// formal: blocked — Project each original Kubernetes error tag and delegate the raw status, Hyper failure or source chain. | kube and HTTP | cma_sandbox_contract::receiver_settlement::kube_observation owns the returned categories. | receiver_settlement::tests::kube_dependency_statuses_preserve_terminal_and_unknown_evidence
pub fn kube_failure(error: &kube::Error) -> SettlementFailure {
    use kube::client::UpgradeConnectionError as Upgrade;

    let observed = match error {
        kube::Error::Api(response) => KubeObservation::Status(response.code),
        kube::Error::UpgradeConnection(Upgrade::ProtocolSwitch(status)) => {
            KubeObservation::Status(status.as_u16())
        }
        kube::Error::HyperError(error)
        | kube::Error::UpgradeConnection(Upgrade::GetPendingUpgrade(error)) => {
            return hyper_failure(error);
        }
        kube::Error::SerdeError(_) | kube::Error::BuildRequest(_) | kube::Error::Auth(_) => {
            KubeObservation::InvalidRequest
        }
        kube::Error::UpgradeConnection(_) => KubeObservation::IncompatibleUpgrade,
        _ => return transport_failure(error),
    };
    kube_observation(observed)
}
