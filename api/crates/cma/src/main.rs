//! CMA control plane composition while replacement resource routes are rebuilt.
// Tests drive raw driver sessions to construct the faults the guarded
// terminal commands defend against (#3288).
#![cfg_attr(test, allow(clippy::disallowed_methods))]
// Avoid libc allocator retention and contention across async worker threads.
#[global_allocator]
static GLOBAL_ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(test)]
#[path = "../../cmaeg/tests/support/global_allocator.rs"]
mod global_allocator_tests;

mod activity;
mod agent_access;
mod agent_access_worker;
mod agent_lifecycle;
mod agent_manager;
mod agent_models;
mod auth;
use cma_agent_manager::background;
mod binding_diagnostics;
mod bot_setups;
mod commands;
mod composition;
mod concurrency;
mod config;
mod connections;
mod control_admission;
#[cfg(test)]
mod dependency_test_support;
mod diagnostic_format;
mod diagnostic_request;
#[cfg(test)]
mod document_mongo_integration_tests;
use cma_documents::document_storage;
use cma_documents::mongo_store::quota_cli as document_quota_cli;
mod expensive_reads;
mod gateway;
mod guild;
mod health;
#[allow(dead_code)] // Retention preparation has no qualified production deletion provider.
#[path = "home_backup_expiry/supervision.rs"]
mod home_backup_expiry;
mod image_manager_retirement;
mod media_continuations;
mod outbox;
mod runtime_policy;
use cma_agent_manager::producer_token;
#[cfg(test)]
#[path = "../../cma-agent-manager/src/producer_token/oauth/test_support.rs"]
mod producer_token_fixture;
#[cfg(test)]
use cma_auth::permissions;
mod profile_authoring;
mod profile_policy {
    pub(crate) use cma_platform::secret_scanner::{GitleaksScanner, REDACTED};
    use layer1_public::rest::ProfileRoutePolicy;

    pub(crate) fn profile_route_policy() -> ProfileRoutePolicy {
        let (capacity_bounds, public_value_scanner) =
            cma_platform::profile_policy::profile_route_policy();
        ProfileRoutePolicy {
            capacity_bounds,
            public_value_scanner,
        }
    }
}
mod projections;
mod provider_tool_relay;
mod public_streams;
#[cfg(feature = "qualification-hooks")]
mod qualification;
mod rate_limit;
mod read_telemetry;
mod readiness_diagnostics;
mod retirement_archive;
mod runtime_pointer;
mod runtime_request_audit;
mod sandbox;
mod sandbox_metrics;
mod sandbox_usage_export;
mod shutdown;
mod startup;
mod startup_timing;
mod store;
mod telemetry;
mod trigger;
mod usage_billing;
mod warm_pools_v2;
mod worker_supervision;

use std::sync::Arc;

pub(crate) use projections::{rest_links, rest_router, REST_LINKS};
use startup::serve;

use axum::{
    body::Body,
    extract::{Request, State},
    http::{header, HeaderMap, HeaderName, HeaderValue, Method},
    middleware::Next,
    response::Response,
    Router,
};
use tower_http::{
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    trace::{DefaultOnRequest, DefaultOnResponse, TraceLayer},
};
use tracing::Level;

pub(crate) const REQUEST_BODY_LIMIT_BYTES: usize = 2 * 1024 * 1024;

const DEFAULT_LOG_FILTER: &str = "info";
const X_REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

fn main() {
    let mut arguments = std::env::args_os().skip(1);
    if arguments.next().as_deref() == Some(std::ffi::OsStr::new("--allocator-self-test")) {
        // Qualify this executable's allocator before Tokio starts threads or
        // any serving, configuration, metrics or database composition runs.
        if arguments.next().is_some() {
            eprintln!("usage: cma --allocator-self-test");
            std::process::exit(2);
        }
        if let Err(error) = cma_allocator_qualification::run() {
            eprintln!("allocator-self-test outcome=failed error={error}");
            std::process::exit(1);
        }
        return;
    }
    startup::runtime().block_on(run());
}

async fn run() {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    if arguments == ["--print-build-info"] {
        if let Err(error) = health::print_build_info() {
            eprintln!("{error}");
            std::process::exit(2);
        }
        return;
    }
    if arguments.first().is_some_and(|value| {
        matches!(
            value.as_str(),
            "--measured-capture"
                | "--measured-preview"
                | "--measured-freeze"
                | "--measured-evidence-read"
                | "--measured-period-read"
                | "--measured-period-replay"
                | "--measured-index-backfill"
                | "--measured-index-certify"
        )
    }) {
        match store::measured_capture::command::run(&arguments).await {
            Ok(receipt) => println!("{receipt}"),
            Err(reason) => {
                eprintln!("{reason}");
                std::process::exit(2);
            }
        }
        return;
    }
    if store::turn_budget_inventory::is_command(&arguments) {
        match store::turn_budget_inventory::command(&arguments).await {
            Ok(receipt) => println!("{receipt}"),
            Err(reason) => {
                eprintln!("{reason}");
                std::process::exit(2);
            }
        }
        return;
    }
    if store::home_backups::evidence_export::cli::is_command(&arguments) {
        match store::home_backups::evidence_export::cli::command(&arguments).await {
            Ok(receipt) => println!("{receipt}"),
            Err(reason) => {
                eprintln!("{reason}");
                std::process::exit(2);
            }
        }
        return;
    }
    if store::sandbox_usage_export::run_repair_command(&arguments).await {
        return;
    }
    if retirement_archive::is_command(&arguments) {
        match retirement_archive::command(&arguments).await {
            Ok(summary) => println!("{summary}"),
            Err(reason) => {
                eprintln!("{reason}");
                std::process::exit(2);
            }
        }
        return;
    }
    let recovery = match store::agent_inspection_park::command(&arguments).await {
        Some(result) => Some(result),
        None => store::command_reconciliation_recovery::command(&arguments).await,
    };
    if let Some(result) = recovery {
        match result {
            Ok(receipt) => println!("{receipt}"),
            Err(reason) => {
                eprintln!("{reason}");
                std::process::exit(2);
            }
        }
        return;
    }
    if arguments.len() == 3 && arguments[0] == "--ledger-collection-observation" {
        if let Err(error) = store::ledger_collection::command(
            std::path::Path::new(&arguments[1]),
            std::path::Path::new(&arguments[2]),
        )
        .await
        {
            eprintln!("{error}");
            std::process::exit(2);
        }
        return;
    }
    if arguments
        .first()
        .is_some_and(|argument| argument == "--task-audit")
    {
        if arguments.len() != 3 {
            eprintln!("usage: cma --task-audit PRIVATE_SELECTION PRIVATE_NEW_FILE");
            std::process::exit(2);
        }
        if let Err(error) = store::task_audit::command(
            std::path::Path::new(&arguments[1]),
            std::path::Path::new(&arguments[2]),
        )
        .await
        {
            eprintln!("task audit refused: {error}");
            std::process::exit(2);
        }
        return;
    }
    if arguments.len() == 3 && arguments[0] == "--ledger-census" {
        if let Err(error) = store::ledger_census::command(
            std::path::Path::new(&arguments[1]),
            std::path::Path::new(&arguments[2]),
        )
        .await
        {
            eprintln!("{error}");
            std::process::exit(2);
        }
        return;
    }
    if arguments.len() == 3 && arguments[0] == "--ledger-retirement-snapshot" {
        if let Err(error) =
            store::ledger_retirement::command(&arguments[1], std::path::Path::new(&arguments[2]))
                .await
        {
            eprintln!("{error}");
            std::process::exit(2);
        }
        return;
    }

    runtime_request_audit::init_tracing(DEFAULT_LOG_FILTER);

    if document_quota_cli::is_command(&arguments) {
        match composition::document_persistence::quota_command(&arguments).await {
            Ok(result) => println!("{result}"),
            Err(reason) => {
                eprintln!("document quota command refused: {reason}");
                std::process::exit(2);
            }
        }
        return;
    }
    if store::migrations::is_command(&arguments) {
        store::migrations::run_command_line(&arguments).await;
        return;
    }
    if store::segment_operations::is_command(&arguments) {
        match store::segment_operations::command(&arguments).await {
            Ok(result) => println!("{result}"),
            Err(reason) => {
                eprintln!("Agent log operation refused: {reason}");
                std::process::exit(2);
            }
        }
        return;
    }
    if arguments == ["--print-runtime-role"] {
        match std::env::var("CHRONO_MONGODB_DATABASE") {
            Ok(database) => println!(
                "{}",
                store::isolation::replicas::role(
                    &database,
                    std::env::var("CHRONO_AGENT_MANAGER_REPLICAS_ENABLED").as_deref() == Ok("true"),
                )
            ),
            Err(_) => {
                eprintln!("CHRONO_MONGODB_DATABASE is required");
                std::process::exit(2)
            }
        }
        return;
    }
    if let Some(result) = store::backfill_progress_command(&arguments).await {
        match result {
            Ok(result) => println!("{result}"),
            Err(message) => {
                eprintln!("{message}");
                std::process::exit(2);
            }
        }
        return;
    }
    if arguments
        .first()
        .is_some_and(|argument| argument == "--runtime-pointer")
    {
        if let Err(error) = runtime_pointer::operator::command(&arguments).await {
            eprintln!("{error}");
            std::process::exit(2);
        }
        return;
    }
    #[cfg(feature = "qualification-hooks")]
    if let Some(options) = qualification::startup_options(&arguments) {
        let options = options.unwrap_or_else(|message| {
            eprintln!("{message}");
            std::process::exit(2);
        });
        if let Err(error) = startup::serve_qualified(options).await {
            tracing::error!(error = %error, "CMA stopped");
            std::process::exit(1);
        }
        return;
    }
    if !arguments.is_empty() && arguments != ["--agent-manager-drain"] {
        eprintln!("usage: cma [--index-catalog | --index-preflight NAMES | --index-size NAMES | --index-verify NAMES | --index-build NAME CHECKSUM IMAGE [SECONDS] | --index-status NAME | --index-abort NAME CHECKSUM IMAGE FENCE | --activity-index-size | --activity-index-build CHECKSUM IMAGE [TIMEOUT_SECONDS] | --print-build-info | --print-runtime-role | --agent-manager-drain | --migration-plan | --migration-status | --migration-apply CHECKSUM IMAGE | --print-migration-role | --ledger-retirement-snapshot SANDBOX PRIVATE_NEW_FILE | --ledger-census PRIVATE_REQUEST PRIVATE_NEW_FILE | --measured-capture SANDBOX FROM TO | --measured-preview SAMPLE FROM TO | --measured-freeze PRIVATE_REQUEST PRIVATE_NEW_FILE | --measured-evidence-read PRIVATE_REQUEST PRIVATE_NEW_FILE | --measured-period-read PRIVATE_REQUEST PRIVATE_NEW_FILE | --measured-period-replay PRIVATE_REQUEST PRIVATE_NEW_FILE | --measured-index-backfill [EXPECTED_PREDECESSOR_SHA256] | --measured-index-certify | --home-backup-catalog-export PRIVATE_NEW_FILE | --task-audit PRIVATE_SELECTION PRIVATE_NEW_FILE | --verify-native-dispatch-evidence PRIVATE_INPUT | --allocator-self-test]");
        std::process::exit(2)
    }
    if let Err(error) = serve().await {
        tracing::error!(error = %error, "CMA stopped");
        std::process::exit(1);
    }
}

fn with_cors(router: Router, origins: Vec<HeaderValue>) -> Router {
    router.layer(axum::middleware::from_fn_with_state(
        Arc::new(CorsPolicy { origins }),
        cors,
    ))
}

#[derive(Clone)]
struct CorsPolicy {
    origins: Vec<HeaderValue>,
}

async fn cors(State(policy): State<Arc<CorsPolicy>>, request: Request, next: Next) -> Response {
    let origin = request
        .headers()
        .get(header::ORIGIN)
        .filter(|origin| policy.origins.iter().any(|allowed| allowed == *origin))
        .cloned();

    if is_cors_preflight(&request) {
        let mut response = Response::new(Body::empty());
        add_preflight_vary(response.headers_mut());
        if requested_cors_method_is_allowed(request.headers())
            && requested_cors_headers_are_allowed(request.headers())
        {
            if let Some(origin) = origin {
                add_cors_grant(response.headers_mut(), origin);
                response.headers_mut().insert(
                    header::ACCESS_CONTROL_ALLOW_METHODS,
                    HeaderValue::from_static("GET, POST, PUT, PATCH, DELETE"),
                );
                response.headers_mut().insert(
                    header::ACCESS_CONTROL_ALLOW_HEADERS,
                    HeaderValue::from_static(
                        "content-type, authorization, last-event-id, idempotency-key, x-request-id, prefer, x-cma-browser-client, x-cma-document-share-token",
                    ),
                );
                response.headers_mut().insert(
                    header::ACCESS_CONTROL_MAX_AGE,
                    HeaderValue::from_static("3600"),
                );
            }
        }
        return response;
    }

    let mut response = next.run(request).await;
    response
        .headers_mut()
        .append(header::VARY, HeaderValue::from_static("origin"));
    if let Some(origin) = origin {
        add_cors_grant(response.headers_mut(), origin);
        let exposed = if response.status() == axum::http::StatusCode::NO_CONTENT
            && response
                .headers()
                .get("preference-applied")
                .is_some_and(|v| v == "return=minimal")
        {
            HeaderValue::from_static("link, retry-after, x-request-id, preference-applied, x-cma-command-id, x-cma-response-id")
        } else {
            HeaderValue::from_static("link, retry-after, x-request-id")
        };
        response
            .headers_mut()
            .insert(header::ACCESS_CONTROL_EXPOSE_HEADERS, exposed);
    }
    response
}

pub(crate) fn is_cors_preflight(request: &Request) -> bool {
    request.method() == Method::OPTIONS
        && request.headers().contains_key(header::ORIGIN)
        && request
            .headers()
            .contains_key(header::ACCESS_CONTROL_REQUEST_METHOD)
}

fn requested_cors_method_is_allowed(headers: &HeaderMap) -> bool {
    headers
        .get(header::ACCESS_CONTROL_REQUEST_METHOD)
        .and_then(|value| Method::from_bytes(value.as_bytes()).ok())
        .is_some_and(|method| {
            matches!(
                method,
                Method::GET | Method::POST | Method::PUT | Method::PATCH | Method::DELETE
            )
        })
}

fn requested_cors_headers_are_allowed(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::ACCESS_CONTROL_REQUEST_HEADERS)
        .iter()
        .all(|value| {
            value.to_str().is_ok_and(|raw| {
                raw.trim().is_empty()
                    || raw.split(',').all(|candidate| {
                        matches!(
                            candidate.trim().to_ascii_lowercase().as_str(),
                            "content-type"
                                | "authorization"
                                | "last-event-id"
                                | "idempotency-key"
                                | "x-request-id"
                                | "prefer"
                                | "x-cma-browser-client"
                                | "x-cma-document-share-token"
                        )
                    })
            })
        })
}

fn add_cors_grant(headers: &mut HeaderMap, origin: HeaderValue) {
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
        HeaderValue::from_static("true"),
    );
}

fn add_preflight_vary(headers: &mut HeaderMap) {
    for value in [
        "origin",
        "access-control-request-method",
        "access-control-request-headers",
    ] {
        headers.append(header::VARY, HeaderValue::from_static(value));
    }
}

fn with_request_context(router: Router) -> Router {
    router
        .layer(axum::middleware::from_fn(telemetry::http::observe))
        .layer(PropagateRequestIdLayer::new(X_REQUEST_ID))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(diagnostic_request::request_span)
                .on_request(DefaultOnRequest::new().level(Level::INFO))
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .layer(axum::middleware::from_fn(diagnostic_request::scope))
        .layer(SetRequestIdLayer::new(X_REQUEST_ID, MakeRequestUuid))
        .layer(axum::middleware::from_fn(
            diagnostic_request::discard_unusable_request_id,
        ))
}

#[cfg(test)]
mod public_signup_abuse_tests;

#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;
