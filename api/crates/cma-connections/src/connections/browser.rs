//! Browser authentication coordination. NyxID retains its hosted handoffs;
//! native subscription intents are durable in CMA. No resource is allocated here.

use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use axum::{
    extract::{FromRequestParts, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Extension, Json, Router,
};
use layer1_public::{
    rest::{SubscriptionKeyStore, SubscriptionSignIn},
    DelegatedCredential,
};
use layer2_core::{
    resource_access::CredentialSource,
    sandbox::SubscriptionDecision,
    trigger_domain::{
        BrokerHandoffState, ServiceConnectionBroker, ServiceConnectionMode, ServiceRequirementState,
    },
    Caller, ServiceId, SubjectId,
};
use layer3_adapter::codex::{CODEX_SUBSCRIPTION_CONNECTION, CONNECTION_SERVICES};
use serde::{Deserialize, Serialize};

use crate::github::RepositoryAccess;
use cma_auth::auth::{service_authorization, AuthState};

use super::{
    targets::{ConnectionTarget, ConnectionTargets},
    CodexSubscriptions,
};

mod authorization;
pub(super) mod repository_access;

pub use crate::rules::ConnectionError;

impl IntoResponse for ConnectionError {
    // formal: core — Render the selected problem with the standard response headers and JSON fields. | rules::problem
    fn into_response(self) -> Response {
        self.response(None)
    }
}

impl ConnectionError {
    /// Another caller needs other words than the browser that shows the problem.
    // formal: core — Select the custom or standard problem detail and render the existing response. | rules::browser_problem_detail
    fn response(self, guidance: Option<&str>) -> Response {
        let (status, code, detail) = crate::rules::problem(self);
        let detail = crate::rules::browser_problem_detail(detail, guidance);
        let status = StatusCode::from_u16(status).expect("connection problem status is valid");
        (status, [(header::CONTENT_TYPE, "application/problem+json"), (header::CACHE_CONTROL, "private, no-store")], Json(serde_json::json!({
            "type":format!("https://spec.chrono-ai.fun/cma/1.0/problems/{code}"),
            "title":"Connection could not continue", "status":status.as_u16(), "code":code, "detail":detail,
        }))).into_response()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckRequest {
    target: ConnectionTarget,
    #[serde(default)]
    active: Option<ActiveConnection>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ActiveConnection {
    service_id: ServiceId,
    intent_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartRequest {
    target: ConnectionTarget,
    service_id: ServiceId,
    intent_id: String,
    #[serde(default)]
    force: bool,
}

#[derive(Serialize)]
struct ConnectionRow {
    service: ServiceId,
    display_name: String,
    kind: &'static str,
    state: ServiceRequirementState,
    connection_mode: &'static str,
}

#[derive(Serialize)]
struct ConnectionReport {
    owner: String,
    ready: bool,
    checked_at: String,
    services: Vec<ConnectionRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    active_state: Option<BrokerHandoffState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    service_authorization_recovery: Option<bool>,
}

#[derive(Serialize)]
struct StartedConnection {
    owner: String,
    service_id: ServiceId,
    intent_id: String,
    hosted_url: String,
    expires_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_code: Option<String>,
}

pub struct BrowserConnections {
    targets: Arc<dyn ConnectionTargets>,
    sign_in: SubscriptionSignIn,
    broker: Arc<dyn ServiceConnectionBroker>,
    subscriptions: Arc<CodexSubscriptions>,
    repository_access: Option<Arc<dyn RepositoryAccess>>,
    repository_scope_check: bool,
    github_connection_approval: bool,
}

impl BrowserConnections {
    // formal: no decision — Assemble the supplied browser route dependencies and feature settings.
    pub fn new(
        targets: Arc<dyn ConnectionTargets>,
        keys: Arc<dyn SubscriptionKeyStore>,
        broker: Arc<dyn ServiceConnectionBroker>,
        subscriptions: Arc<CodexSubscriptions>,
        repository_access: Option<Arc<dyn RepositoryAccess>>,
        repository_scope_check: bool,
        github_connection_approval: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            sign_in: SubscriptionSignIn::new(CODEX_SUBSCRIPTION_CONNECTION, keys),
            targets,
            broker,
            subscriptions,
            repository_access,
            repository_scope_check,
            github_connection_approval,
        })
    }

    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    // formal: no decision — Set the supplied repository broker and scope flag for test fixtures.
    pub fn configure_repository_for_test(
        &mut self,
        repository_access: Arc<dyn RepositoryAccess>,
        scope_check: bool,
    ) {
        self.repository_access = Some(repository_access);
        self.repository_scope_check = scope_check;
    }

    // formal: blocked — Tokio join! and the async target and broker traits supply observations. use_requirements_first, select_connection_metadata, active_subscription_intent, connection_row_labels and project_requirement_state govern the request plan and row projection. | ready_agent_and_active_handoff_have_distinct_provider_reads
    async fn check(
        &self,
        caller: &Caller,
        request: CheckRequest,
    ) -> Result<ConnectionReport, ConnectionError> {
        let started = std::time::Instant::now();
        let services = self.targets.services(caller, &request.target).await;
        check_timing("target_authorization", started, services.is_ok());
        let services = services?;
        // A ready Agent needs fresh requirements, but no catalog or repair choices.
        // Do not start metadata speculatively: resolving its credential can refresh
        // OAuth custody, which must not be cancelled by a successful early return.
        let ordinary_agent = crate::rules::use_requirements_first(
            matches!(&request.target, ConnectionTarget::Agent { .. }),
            request.active.is_some(),
        );
        let requirements_read = async {
            let started = std::time::Instant::now();
            let result = self.broker.requirements(&caller.subject, &services).await;
            check_timing("requirements", started, result.is_ok());
            result
        };
        let metadata_read = async {
            let started = std::time::Instant::now();
            let result = self
                .broker
                .describe_services(&caller.subject, &services)
                .await;
            check_timing("metadata", started, result.is_ok());
            result
        };
        tokio::pin!(metadata_read);
        let (requirements, completed_metadata) = if ordinary_agent {
            (requirements_read.await, None)
        } else {
            let (requirements, metadata) = tokio::join!(requirements_read, &mut metadata_read);
            (requirements, Some(metadata))
        };
        let requirements = requirements.map_err(|_| ConnectionError::Unavailable)?;
        let expected = services.iter().map(ServiceId::as_str).collect::<Vec<_>>();
        let reported = requirements
            .iter()
            .map(|requirement| requirement.service.as_str())
            .collect::<Vec<_>>();
        let ordered = crate::rules::same_ordered_services(&expected, &reported);
        let satisfied = ordered
            && ordinary_agent
            && crate::rules::all_services_ready(
                &requirements
                    .iter()
                    .map(|row| row.state == ServiceRequirementState::Satisfied)
                    .collect::<Vec<_>>(),
            );
        use crate::rules::ConnectionMetadata;
        let metadata = match crate::rules::select_connection_metadata(
            ordered,
            ordinary_agent,
            satisfied,
            completed_metadata,
        )? {
            ConnectionMetadata::Skip => Vec::new(),
            ConnectionMetadata::Read => metadata_read
                .await
                .map_err(|_| ConnectionError::Unavailable)?,
            ConnectionMetadata::Use(result) => result.map_err(|_| ConnectionError::Unavailable)?,
        };
        let metadata_ids = metadata
            .iter()
            .map(|item| item.service.as_str())
            .collect::<Vec<_>>();
        let intent = crate::rules::active_subscription_intent(
            request
                .active
                .as_ref()
                .map(|active| (active.service_id.as_str(), active.intent_id.as_str())),
            &expected,
            &metadata_ids,
        )?;
        let active_state = if let Some(intent) = intent {
            Some(
                self.subscriptions
                    .status(&caller.subject, intent)
                    .await
                    .map_err(|_| ConnectionError::Changed)?
                    .state,
            )
        } else {
            None
        };
        let rows = requirements
            .into_iter()
            .map(|requirement| {
                use crate::rules::RowMode;
                let service = requirement.service.as_str();
                let descriptor = crate::rules::first_service_index(service, &metadata_ids)
                    .map(|index| &metadata[index]);
                let mode = match descriptor.map(|item| item.connection_mode) {
                    Some(ServiceConnectionMode::Hosted) => RowMode::Hosted,
                    Some(ServiceConnectionMode::Manual) => RowMode::Manual,
                    _ => RowMode::Unknown,
                };
                let labels = crate::rules::connection_row_labels(
                    service,
                    descriptor.and_then(|item| item.display_name.as_deref()),
                    CONNECTION_SERVICES.contains(service),
                    mode,
                );
                let state = crate::rules::project_requirement_state(
                    requirement.state,
                    ServiceRequirementState::Missing,
                    service,
                    request
                        .active
                        .as_ref()
                        .map(|active| active.service_id.as_str()),
                    active_state.map(|state| state == BrokerHandoffState::Satisfied),
                );
                ConnectionRow {
                    service: requirement.service,
                    display_name: labels.display_name.to_owned(),
                    kind: labels.kind,
                    state,
                    connection_mode: labels.connection_mode,
                }
            })
            .collect::<Vec<_>>();
        Ok(ConnectionReport {
            owner: caller.subject.to_string(),
            ready: crate::rules::all_services_ready(
                &rows
                    .iter()
                    .map(|row| row.state == ServiceRequirementState::Satisfied)
                    .collect::<Vec<_>>(),
            ),
            checked_at: layer2_core::now_rfc3339(),
            services: rows,
            active_state,
            service_authorization_recovery: None,
        })
    }

    // formal: blocked — UUID and Reqwest URL parsing and the async ConnectionTargets and broker ports supply input to select_browser_service, first_service_index, handoff_plan and admit_browser_handoff_url. | start_refusals_keep_wire_problem_and_provider_order
    async fn start(
        &self,
        caller: &Caller,
        request: StartRequest,
    ) -> Result<StartedConnection, ConnectionError> {
        if uuid::Uuid::parse_str(&request.intent_id).is_err() {
            return Err(ConnectionError::Invalid);
        }
        let services = self.targets.services(caller, &request.target).await?;
        let services = services.iter().map(ServiceId::as_str).collect::<Vec<_>>();
        if !crate::rules::select_browser_service(
            request.service_id.as_str(),
            &services,
            request.force,
        ) {
            return Err(ConnectionError::Invalid);
        }
        if !self
            .sign_in
            .permits(&caller.subject, request.service_id.as_str())
            .await
        {
            return Err(ConnectionError::SubscriptionCaller);
        }
        let metadata = self
            .broker
            .describe_services(&caller.subject, std::slice::from_ref(&request.service_id))
            .await
            .map_err(|_| ConnectionError::Unavailable)?;
        let metadata_ids = metadata
            .iter()
            .map(|item| item.service.as_str())
            .collect::<Vec<_>>();
        let first = crate::rules::first_service_index(request.service_id.as_str(), &metadata_ids)
            .ok_or(ConnectionError::Unavailable)?;
        let descriptor = metadata
            .into_iter()
            .nth(first)
            .ok_or(ConnectionError::Unavailable)?;
        use crate::rules::{handoff_plan, HandoffMode, HandoffPlan};
        let mode = match descriptor.connection_mode {
            ServiceConnectionMode::Hosted => HandoffMode::Hosted,
            ServiceConnectionMode::Manual => HandoffMode::Manual(descriptor.setup_url),
            ServiceConnectionMode::Unknown => HandoffMode::Unknown,
        };
        let plan =
            handoff_plan(mode, request.service_id.as_str()).ok_or(ConnectionError::Unavailable)?;
        let (hosted_url, expires_at, user_code) = match plan {
            HandoffPlan::Hosted { read_code } => {
                let handoff = self
                    .broker
                    .create_handoff(&caller.subject, &request.service_id, &request.intent_id)
                    .await
                    .map_err(|_| ConnectionError::Unavailable)?;
                let code = if read_code {
                    Some(
                        self.subscriptions
                            .status(&caller.subject, &request.intent_id)
                            .await
                            .map_err(|_| ConnectionError::Changed)?
                            .device
                            .user_code,
                    )
                } else {
                    None
                };
                (handoff.hosted_url, handoff.expires_at, code)
            }
            HandoffPlan::Manual { url, seconds } => (
                url,
                layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(seconds)),
                None,
            ),
        };
        let url = reqwest::Url::parse(&hosted_url).map_err(|_| ConnectionError::Unavailable)?;
        if !crate::rules::admit_browser_handoff_url(url.scheme(), url.username(), url.password()) {
            return Err(ConnectionError::Unavailable);
        }
        Ok(StartedConnection {
            owner: caller.subject.to_string(),
            service_id: request.service_id,
            intent_id: request.intent_id,
            hosted_url,
            expires_at,
            user_code,
        })
    }
}

#[derive(Clone)]
pub struct ConsentCaller {
    pub caller: Caller,
    pub credential_source: CredentialSource,
    pub session_owner: Option<SubjectId>,
    /// The browser's own sign-in. The owner review reads live grants with it.
    pub credential: Option<DelegatedCredential>,
}

// formal: no decision — Mount the existing handlers on their paths and install the supplied state and auth.
pub fn router<C, A>(state: Arc<BrowserConnections>, auth: Arc<AuthState>) -> Router
where
    C: FromRequestParts<Arc<BrowserConnections>> + Into<Caller> + Send + 'static,
    A: FromRequestParts<Arc<BrowserConnections>> + Into<ConsentCaller> + Send + 'static,
    // The owner review explains a missing sign-in, so it receives the refusal.
    A::Rejection: Send,
{
    Router::new()
        .route("/auth/connections/check", post(check::<C>))
        .route(
            "/auth/connections/repository-access",
            post(repository_access::report::<C>),
        )
        .route("/auth/connections/start", post(start::<C>))
        .route("/auth/connections/cancel", post(cancel::<C>))
        .route(
            service_authorization::START_PATH,
            post(authorization::start::<A>).get(authorization::page::<A>),
        )
        .with_state(state)
        .layer(Extension(auth))
}

// formal: core — Publish the recovery field from the original recovery setting and service kinds. | rules::authorization_recovery
async fn check<C>(
    State(state): State<Arc<BrowserConnections>>,
    Extension(auth): Extension<Arc<AuthState>>,
    caller: C,
    Json(request): Json<CheckRequest>,
) -> Result<Response, ConnectionError>
where
    C: Into<Caller>,
{
    let caller = caller.into();
    let mut report = state.check(&caller, request).await?;
    let available = auth.service_authorization_recovery_available();
    let kinds = report
        .services
        .iter()
        .map(|row| row.kind)
        .collect::<Vec<_>>();
    report.service_authorization_recovery = crate::rules::authorization_recovery(available, &kinds);
    Ok(no_store(report))
}

// formal: core — Add the exact subscription attribution only after the owner-bound start succeeds. | rules::browser_subscription_decision
async fn start<C>(
    State(state): State<Arc<BrowserConnections>>,
    caller: C,
    Json(request): Json<StartRequest>,
) -> Result<Response, ConnectionError>
where
    C: Into<Caller>,
{
    let caller = caller.into();
    let force = request.force;
    let started = state.start(&caller, request).await?;
    let mut response = no_store(&started);
    use crate::rules::BrowserSubscriptionDecision;
    if let Some(decision) = crate::rules::browser_subscription_decision(started.service_id.as_str(), force) {
        response.extensions_mut().insert(match decision {
            BrowserSubscriptionDecision::Start => SubscriptionDecision::Start,
            BrowserSubscriptionDecision::Reconnect => SubscriptionDecision::Reconnect,
        });
    }
    Ok(response)
}

// formal: blocked — ConnectionTargets supplies the required services and CodexSubscriptions commits the checked cancellation intent. | cancel_requires_a_selected_service_before_cancelling_subscription
async fn cancel<C>(
    State(state): State<Arc<BrowserConnections>>,
    caller: C,
    Json(request): Json<CheckRequest>,
) -> Result<Response, ConnectionError>
where
    C: Into<Caller>,
{
    let caller = caller.into();
    let services = state.targets.services(&caller, &request.target).await?;
    let services = services.iter().map(ServiceId::as_str).collect::<Vec<_>>();
    let active = request
        .active
        .as_ref()
        .map(|active| (active.service_id.as_str(), active.intent_id.as_str()));
    let mut response = no_store(serde_json::json!({"cancelled":true}));
    if let Some(intent) = crate::rules::cancel_subscription_intent(active, &services)? {
        if !state
            .sign_in
            .permits(&caller.subject, CODEX_SUBSCRIPTION_CONNECTION)
            .await
        {
            return Err(ConnectionError::SubscriptionCaller);
        }
        state
            .subscriptions
            .cancel(&caller.subject, intent)
            .await
            .map_err(|_| ConnectionError::Changed)?;
        response
            .extensions_mut()
            .insert(SubscriptionDecision::Cancel);
    }
    Ok(response)
}

// formal: no decision — Serialize the supplied response with its fixed cache header.
fn no_store(body: impl Serialize) -> Response {
    ([(header::CACHE_CONTROL, "private, no-store")], Json(body)).into_response()
}

// formal: no decision — Emit the supplied phase result and elapsed time.
fn check_timing(phase: &'static str, started: std::time::Instant, success: bool) {
    tracing::info!(
        phase,
        elapsed_ms = started.elapsed().as_millis() as u64,
        success,
        "Connection check phase completed"
    );
}

#[cfg(any(test, feature = "test-support"))]
#[path = "browser_tests.rs"]
pub(super) mod tests;
