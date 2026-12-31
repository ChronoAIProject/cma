//! Public owner routing reuses the serving operation's domain authorization.
use super::{ingress, relay_diagnostics::RelayDiagnostic, Refusal, Relay};
use axum::{
    extract::Request,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use cma_conversation_service::relay_public_access_policy::{
    relay_access_failure, relay_browser_match_order, relay_browser_query_key, relay_browser_read,
    relay_file_purpose, relay_mutation_principal, relay_public_action, relay_public_entry,
    relay_public_route, relay_read_failure, relay_wrapped_access_failure, RelayAccessFailure,
    RelayAccessStoreFailure, RelayPublicAction, RelayPublicEntryRefusal, RelayPublicFailure,
    RelayPublicNonFile, RelayPublicOperation as Operation, RelayPublicRefusal as RouteRefusal,
    RelayPublicRoute, RelayReadFailure,
};
use layer2_core::{
    resource_access::{
        AccessPurpose, CallerContext, ResourceAccessService, ResourceCapability, ResourceTarget,
    },
    sandbox::{
        agent_attachments::AgentAttachmentService,
        agent_filesystem::{AgentFileService, FileWriteTarget},
        AgentReadService,
    },
    AgentId,
};
use std::{sync::Arc, time::SystemTime};

pub(super) fn authorize_public<'a>(
    relay: &'a Relay,
    id: &'a AgentId,
    request: &'a Request,
    diagnostic: Option<&'a RelayDiagnostic>,
    browser_proof: Option<&'a crate::auth::relay::BrowserRelayProof>,
    capture_write_target: bool,
) -> impl std::future::Future<
    Output = Result<Option<layer2_core::sandbox::agent_filesystem::FileWriteTarget>, Response>,
> + use<'a> {
    let access = relay.public_access.get();
    let context = request
        .extensions()
        .get::<layer2_core::resource_access::CallerContext>();
    let credential = request
        .extensions()
        .get::<layer1_public::DelegatedCredential>()
        .map(layer1_public::DelegatedCredential::value);
    let input = context.map(|context| PublicRequest {
        id,
        method: request.method(),
        uri: request.uri(),
        headers: ingress::headers(request),
        context,
        credential,
        browser_proof,
        peer_browser: request
            .extensions()
            .get::<crate::auth::relay::PeerBrowserReceipt>(),
        capture_write_target,
    });
    async move {
        let (access, input) =
            relay_public_entry(access, input).map_err(|refusal| match refusal {
                RelayPublicEntryRefusal::Unavailable => {
                    super::http::unavailable_with(diagnostic, Refusal::AuthorizationUnavailable)
                }
                RelayPublicEntryRefusal::MissingRequester => {
                    StatusCode::UNAUTHORIZED.into_response()
                }
            })?;
        access.authorize(input).await.map_err(|error| {
            if let (Some(diagnostic), PublicRefusal::Status(StatusCode::SERVICE_UNAVAILABLE)) =
                (diagnostic, &error)
            {
                diagnostic.record_authorization_unavailable();
            }
            refusal(error)
        })
    }
}

pub(super) struct PublicRequest<'a> {
    pub id: &'a AgentId,
    pub method: &'a Method,
    pub uri: &'a Uri,
    pub headers: &'a HeaderMap,
    pub context: &'a CallerContext,
    pub credential: Option<&'a str>,
    pub browser_proof: Option<&'a crate::auth::relay::BrowserRelayProof>,
    pub peer_browser: Option<&'a crate::auth::relay::PeerBrowserReceipt>,
    pub capture_write_target: bool,
}

#[async_trait::async_trait]
pub(super) trait PublicAuthorization: Send + Sync {
    async fn authorize(
        &self,
        request: PublicRequest<'_>,
    ) -> Result<Option<FileWriteTarget>, PublicRefusal>;

    async fn project_browser(
        &self,
        _proof: &crate::auth::relay::BrowserRelayProof,
        _method: &Method,
        _uri: &Uri,
    ) -> Result<crate::auth::relay::PeerBrowserClaim, StatusCode> {
        Err(StatusCode::SERVICE_UNAVAILABLE)
    }
}

#[derive(Debug)]
pub(super) enum PublicRefusal {
    Status(StatusCode),
    AccountDeletionInProgress,
}
impl From<StatusCode> for PublicRefusal {
    fn from(status: StatusCode) -> Self {
        Self::Status(status)
    }
}

pub(crate) struct PublicAccess {
    auth: Arc<crate::auth::AuthState>,
    reads: Arc<AgentReadService>,
    access: Arc<ResourceAccessService>,
    files: Arc<AgentFileService>,
    attachments: Arc<AgentAttachmentService>,
}
impl PublicAccess {
    pub(crate) fn new(
        auth: Arc<crate::auth::AuthState>,
        reads: Arc<AgentReadService>,
        access: Arc<ResourceAccessService>,
        adapter: Arc<dyn layer3_adapter::SandboxAdapter>,
    ) -> Arc<Self> {
        Arc::new(Self {
            auth,
            reads,
            access: access.clone(),
            files: AgentFileService::new(access.clone(), adapter.clone()),
            attachments: AgentAttachmentService::new(access, adapter),
        })
    }
}

#[async_trait::async_trait]
impl PublicAuthorization for PublicAccess {
    async fn authorize(
        &self,
        request: PublicRequest<'_>,
    ) -> Result<Option<FileWriteTarget>, PublicRefusal> {
        let PublicRequest {
            id,
            method,
            uri,
            headers,
            context,
            credential,
            browser_proof,
            peer_browser,
            capture_write_target,
        } = request;
        let operation = operation(method, uri)?;
        if !relay_browser_match_order(
            browser_proof.map(|proof| proof.matches(method, uri)),
            || peer_browser.map(|proof| proof.matches(method, uri)),
        ) {
            return Err(StatusCode::UNAUTHORIZED.into());
        }
        let caller = crate::auth::relay::RelayCaller::verify(
            self.auth.clone(),
            headers,
            context,
            credential,
            browser_proof,
            peer_browser,
        )
        .await?;
        let mut write_target = None;
        match relay_public_action(operation) {
            RelayPublicAction::Files(capability, mutation) => {
                let purpose = relay_file_purpose(mutation.then(SystemTime::now));
                write_target = self
                    .files
                    .authorize_runtime_operation(
                        context,
                        credential,
                        id,
                        capability,
                        purpose,
                        capture_write_target,
                    )
                    .await
                    .map_err(|error| {
                        let access = match error {
                            layer2_core::sandbox::agent_filesystem::AgentFileError::Access(
                                error,
                            ) => Some(access_failure(error)),
                            _ => None,
                        };
                        public_failure(relay_wrapped_access_failure(access))
                    })?;
            }
            RelayPublicAction::NonFile(non_file) => {
                self.authorize_non_file(non_file, context, credential, id)
                    .await?
            }
        }
        caller.current().await.map_err(PublicRefusal::from)?;
        Ok(write_target)
    }

    async fn project_browser(
        &self,
        proof: &crate::auth::relay::BrowserRelayProof,
        method: &Method,
        uri: &Uri,
    ) -> Result<crate::auth::relay::PeerBrowserClaim, StatusCode> {
        proof.peer_claim(&self.auth, method, uri).await
    }
}

impl PublicAccess {
    fn authorize_non_file<'a>(
        &'a self,
        operation: RelayPublicNonFile,
        context: &'a CallerContext,
        credential: Option<&'a str>,
        id: &'a AgentId,
    ) -> std::pin::Pin<Box<impl std::future::Future<Output = Result<(), PublicRefusal>> + 'a>> {
        // Keep unrelated operation temporaries out of the file authorization poll frame.
        Box::pin(async move {
            match operation {
                RelayPublicNonFile::PreferencesOrSettings => {
                    let observed_permission = context.validate_principal().then(|| {
                        context
                            .caller
                            .authorization
                            .allows(layer2_core::Capability::UseOwnSandboxes)
                    });
                    if !relay_mutation_principal(observed_permission) {
                        return Err(StatusCode::FORBIDDEN.into());
                    }
                    let target = ResourceTarget::Agent {
                        agent_id: id.clone(),
                    };
                    let authorized = self
                        .access
                        .authorize(
                            context,
                            credential,
                            &target,
                            ResourceCapability::OperateAgent,
                            AccessPurpose::Mutation {
                                started_at: SystemTime::now(),
                            },
                        )
                        .await
                        .map_err(access_error)?;
                    self.access
                        .validate_read_result(
                            &authorized,
                            &target,
                            ResourceCapability::OperateAgent,
                        )
                        .await
                        .map_err(access_error)?;
                }
                RelayPublicNonFile::Models => {
                    let read = self
                        .reads
                        .configuration_authorized(context, credential, id)
                        .await
                        .map_err(read_error)?;
                    self.reads
                        .validate_configuration_read(&read)
                        .await
                        .map_err(read_error)?;
                }
                RelayPublicNonFile::Skills => {
                    self.reads
                        .lineage(&context.caller, id)
                        .await
                        .map_err(read_error)?;
                }
                RelayPublicNonFile::Recovery => {
                    self.reads
                        .recovery_lineage(&context.caller, id)
                        .await
                        .map_err(read_error)?;
                }
                RelayPublicNonFile::Attachment => {
                    self.attachments
                        .authorize_runtime_upload(context, credential, id)
                        .await
                        .map_err(|error| {
                            let access = match error {
                                layer2_core::sandbox::agent_attachments::AttachmentError::Access(error) => {
                                    Some(access_failure(error))
                                }
                                _ => None,
                            };
                            public_failure(relay_wrapped_access_failure(access))
                        })?;
                }
            }
            Ok(())
        })
    }
}

fn operation(method: &Method, uri: &Uri) -> Result<Operation, StatusCode> {
    let suffix = uri
        .path()
        .strip_prefix("/api/v1/agents/")
        .and_then(|path| path.split_once('/'))
        .map(|(_, suffix)| suffix);
    match relay_public_route(method.as_str(), suffix) {
        Ok(RelayPublicRoute::Operation(operation)) => Ok(operation),
        Ok(RelayPublicRoute::BrowserControlRead) => {
            let operation_id_present =
                url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
                    .any(|(key, _)| relay_browser_query_key(key.as_ref()));
            Ok(relay_browser_read(operation_id_present))
        }
        Err(RouteRefusal::MissingAgentRoute) => Err(StatusCode::FORBIDDEN),
        Err(RouteRefusal::UnsupportedOperation) => Err(StatusCode::METHOD_NOT_ALLOWED),
    }
}

fn access_error(error: layer2_core::resource_access::ResourceAccessError) -> PublicRefusal {
    public_failure(relay_access_failure(access_failure(error)))
}

fn access_failure(error: layer2_core::resource_access::ResourceAccessError) -> RelayAccessFailure {
    use layer2_core::resource_access::{
        ResourceAccessError::{self, *},
        ResourceAccessStoreError as NativeStore,
    };
    use RelayAccessStoreFailure as StoreFailure;

    match error {
        AccountDeletionInProgress => RelayAccessFailure::AccountDeletionInProgress,
        OwnerAgentSandboxMissing => RelayAccessFailure::OwnerAgentSandboxMissing,
        Access(error) => RelayAccessFailure::Access(error),
        Membership(error) => RelayAccessFailure::Membership(error),
        ResourceAccessError::Store(error) => RelayAccessFailure::Store(match error {
            NativeStore::ShareRecipientUnavailable => StoreFailure::ShareRecipientUnavailable,
            NativeStore::NotFound => StoreFailure::NotFound,
            NativeStore::Conflict => StoreFailure::Conflict,
            NativeStore::Corrupt => StoreFailure::Corrupt,
            NativeStore::AgentSandboxAbsent(_) => StoreFailure::AgentSandboxAbsent,
            NativeStore::Unavailable => StoreFailure::Unavailable,
            NativeStore::UnsafeInteractiveShare => StoreFailure::UnsafeInteractiveShare,
            NativeStore::Capacity => StoreFailure::Capacity,
            NativeStore::Invalid => StoreFailure::Invalid,
            NativeStore::IdempotencyConflict => StoreFailure::IdempotencyConflict,
        }),
    }
}

fn public_failure(failure: RelayPublicFailure) -> PublicRefusal {
    match failure {
        RelayPublicFailure::AccountDeletionInProgress => PublicRefusal::AccountDeletionInProgress,
        RelayPublicFailure::Status(status) => StatusCode::from_u16(status)
            .expect("checked public relay error status")
            .into(),
    }
}

pub(super) fn refusal(error: PublicRefusal) -> axum::response::Response {
    use axum::response::IntoResponse;
    let status = match error {
        PublicRefusal::Status(status) => status,
        PublicRefusal::AccountDeletionInProgress => {
            let mut response = layer1_public::rest::account_deletion_problem(
                layer2_core::account_deletion::AccountDeletionError::InProgress,
            );
            response.headers_mut().insert(
                axum::http::header::CACHE_CONTROL,
                axum::http::HeaderValue::from_static("private, no-store"),
            );
            return response;
        }
    };
    let code = cma_conversation_service::relay_public_access_policy::relay_public_refusal_code(
        status.as_u16(),
    );
    (status, [(axum::http::header::CACHE_CONTROL, "private, no-store"),
        (axum::http::header::CONTENT_TYPE, "application/problem+json")],
        axum::Json(serde_json::json!({"type":"about:blank", "title":"Agent access unavailable",
            "status":status.as_u16(), "code":code, "detail":"Current authority does not permit routing this Agent operation."}))).into_response()
}

fn read_error(error: layer2_core::sandbox::AgentReadError) -> PublicRefusal {
    use layer2_core::sandbox::AgentReadError;
    let source = match error {
        AgentReadError::Access(error) => RelayReadFailure::Access(access_failure(error)),
        AgentReadError::NotFound => RelayReadFailure::NotFound,
        AgentReadError::Forbidden => RelayReadFailure::Forbidden,
        _ => RelayReadFailure::Other,
    };
    public_failure(relay_read_failure(source))
}

#[cfg(test)]
mod browser_tests;
#[cfg(test)]
mod custody_tests;
#[cfg(test)]
pub(crate) mod fixture;
#[cfg(test)]
mod standing_tests;
#[cfg(test)]
mod tests;
