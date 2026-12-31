//! Serve HTTP with a bounded connection age.
//!
//! A long-lived client connection pins every request it carries to one
//! replica, because the Service balances connections rather than requests.
//! Retiring each connection after a bounded age lets new requests rebalance.
//! Retirement is graceful: HTTP/1 closes after its current response, HTTP/2
//! sends GOAWAY and lets open streams finish, and an upgraded connection has
//! already left this server.

use std::{future::Future, time::Duration};

use axum::{extract::connect_info::ConnectInfo, Router};
use hyper_util::{
    rt::{TokioExecutor, TokioIo},
    server::conn::auto,
    service::TowerToHyperService,
};
use tokio::{net::TcpListener, sync::watch};
use tower::Layer as _;

/// Accept until `shutdown` resolves, then retire every connection gracefully
/// and return once all of them have finished, like `axum::serve`.
// formal: blocked — Tokio select and TcpListener deliver accept, expiry and shutdown events. Hyper graceful_shutdown applies the checked single retirement transition. | serving::shutdown_stops_admission_and_waits_for_responses_in_progress
pub async fn serve(
    listener: TcpListener,
    app: Router,
    max_age: Duration,
    shutdown: impl Future<Output = ()>,
) -> std::io::Result<()> {
    let (stop, stopped) = watch::channel(false);
    let (closed, open) = watch::channel(());
    tokio::pin!(shutdown);
    let mut accepted = 0_u64;
    loop {
        let (stream, peer) = tokio::select! {
            result = listener.accept() => match result {
                Ok(pair) => pair,
                Err(error) if retry_accept_immediately(&error) => continue,
                Err(error) => {
                    // Matches axum::serve: back off instead of spinning on EMFILE.
                    tracing::error!(%error, "HTTP accept failed");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
            },
            () = &mut shutdown => break,
        };
        let _ = stream.set_nodelay(true);
        let service = axum::Extension(ConnectInfo(peer)).layer(app.clone());
        let (ordinal, age) = next_connection_age(accepted, max_age);
        accepted = ordinal;
        let mut stopped = stopped.clone();
        let open = open.clone();
        tokio::spawn(async move {
            let builder = auto::Builder::new(TokioExecutor::new());
            let connection = builder.serve_connection_with_upgrades(
                TokioIo::new(stream),
                TowerToHyperService::new(service),
            );
            tokio::pin!(connection);
            let expiry = tokio::time::sleep(age);
            tokio::pin!(expiry);
            let mut retiring = false;
            loop {
                tokio::select! {
                    result = connection.as_mut() => {
                        if let Err(error) = result {
                            tracing::debug!(%peer, error = %error, "HTTP connection ended with an error");
                        }
                        break;
                    }
                    () = &mut expiry, if !retiring => {
                        if crate::rules::begin_retirement(&mut retiring) {
                            connection.as_mut().graceful_shutdown();
                        }
                    }
                    _ = stopped.changed(), if !retiring => {
                        if crate::rules::begin_retirement(&mut retiring) {
                            connection.as_mut().graceful_shutdown();
                        }
                    }
                }
            }
            drop(open);
        });
    }
    drop(listener);
    let _ = stop.send(true);
    drop(open);
    closed.closed().await;
    Ok(())
}

/// Advance the accepted connection ordinal and derive this connection's age limit.
// formal: core — Advance the exact connection ordinal and apply its checked jitter to the supplied age. | rules::accept_ordinal
pub fn next_connection_age(accepted: u64, max_age: Duration) -> (u64, Duration) {
    let (ordinal, percent) = crate::rules::accept_ordinal(accepted);
    (ordinal, jittered(max_age, percent))
}

/// Spread retirements over up to ten percent so connections accepted together
/// do not all reconnect in the same instant.
// formal: core — Supply the configured Duration components to the checked integer scaling and reconstruct the representable result. | rules::jittered_age_parts
fn jittered(age: Duration, percent: u64) -> Duration {
    let (seconds, nanos) =
        crate::rules::jittered_age_parts(age.as_secs(), age.subsec_nanos(), percent);
    Duration::new(seconds, nanos)
}

/// Decide whether an accept error allows an immediate retry.
// formal: blocked — std::io::Error::kind exposes the non-exhaustive std::io::ErrorKind. Project its connection-error variants into the verified retry_accept_now rule. | serving::only_transient_connection_errors_skip_backoff
pub fn retry_accept_immediately(error: &std::io::Error) -> bool {
    use crate::rules::AcceptFailure;
    use std::io::ErrorKind;

    let failure = match error.kind() {
        ErrorKind::ConnectionRefused => AcceptFailure::Refused,
        ErrorKind::ConnectionAborted => AcceptFailure::Aborted,
        ErrorKind::ConnectionReset => AcceptFailure::Reset,
        _ => AcceptFailure::Other,
    };
    crate::rules::retry_accept_now(failure)
}
