//! Public resource authorization for the serving relay.

use crate::relay_public_access_policy::{
    relay_access_failure, relay_browser_query, relay_file_purpose,
    relay_mutation_principal, relay_public_action, relay_public_refusal_code, relay_public_route,
    relay_read_failure, relay_wrapped_access_failure, RelayAccessFailure, RelayAccessStoreFailure,
    RelayPublicAction, RelayPublicFailure, RelayPublicNonFile, RelayPublicOperation as Operation,
    RelayPublicRefusal as RouteRefusal, RelayPublicRoute, RelayReadFailure,
};
use axum::{
    http::{Method, StatusCode, Uri},
    response::Response,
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

#[derive(Debug)]
pub enum PublicRefusal {
    Status(StatusCode),
    AccountDeletionInProgress,
}
impl From<StatusCode> for PublicRefusal {
    // formal: no decision — Preserve the original HTTP status in the typed refusal.
    fn from(status: StatusCode) -> Self {
        Self::Status(status)
    }
}

pub struct RelayPublicAccess {
    reads: Arc<AgentReadService>,
    access: Arc<ResourceAccessService>,
    files: Arc<AgentFileService>,
    attachments: Arc<AgentAttachmentService>,
}

impl RelayPublicAccess {
    // formal: no decision — Retain the supplied resource authorization and adapter services.
    pub fn new(
        reads: Arc<AgentReadService>,
        access: Arc<ResourceAccessService>,
        files: Arc<AgentFileService>,
        attachments: Arc<AgentAttachmentService>,
    ) -> Self {
        Self {
            reads,
            access,
            files,
            attachments,
        }
    }

    // formal: core — Dispatch the original checked route and preserve the selected file target or lower refusal. | relay_public_access_policy::relay_public_action
    pub async fn authorize_selected(
        &self,
        id: &AgentId,
        operation: Operation,
        context: &CallerContext,
        credential: Option<&str>,
        capture_write_target: bool,
    ) -> Result<Option<FileWriteTarget>, PublicRefusal> {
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
        Ok(write_target)
    }

    // formal: core — Apply the original lower reads and mutations selected by the checked action. | relay_public_access_policy::relay_mutation_principal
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

// formal: core — Project the method and Agent suffix and read the existing query only for BrowserControlRead. | relay_public_access_policy::relay_public_route
pub fn operation(method: &Method, uri: &Uri) -> Result<Operation, StatusCode> {
    let suffix = uri
        .path()
        .strip_prefix("/api/v1/agents/")
        .and_then(|path| path.split_once('/'))
        .map(|(_, suffix)| suffix);
    match relay_public_route(method.as_str(), suffix) {
        Ok(RelayPublicRoute::Operation(operation)) => Ok(operation),
        Ok(RelayPublicRoute::BrowserControlRead) => {
            let decoded = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
                .map(|(key, _)| key)
                .collect::<Vec<_>>();
            let keys = decoded.iter().map(|key| key.as_ref()).collect::<Vec<_>>();
            Ok(relay_browser_query(&keys))
        }
        Err(RouteRefusal::MissingAgentRoute) => Err(StatusCode::FORBIDDEN),
        Err(RouteRefusal::UnsupportedOperation) => Err(StatusCode::METHOD_NOT_ALLOWED),
    }
}

// formal: core — Apply the checked public outcome for the original lower access error. | relay_public_access_policy::relay_access_failure
fn access_error(error: layer2_core::resource_access::ResourceAccessError) -> PublicRefusal {
    public_failure(relay_access_failure(access_failure(error)))
}

// formal: no decision — Project the exact lower error variants without their unused payloads.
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

// formal: no decision — Convert the checked status or carry the distinct account-deletion result.
fn public_failure(failure: RelayPublicFailure) -> PublicRefusal {
    match failure {
        RelayPublicFailure::AccountDeletionInProgress => PublicRefusal::AccountDeletionInProgress,
        RelayPublicFailure::Status(status) => StatusCode::from_u16(status)
            .expect("checked public relay error status")
            .into(),
    }
}

// formal: core — Emit the checked status and refusal label or the caller's account-deletion problem. | relay_public_access_policy::relay_public_refusal_code
pub fn refusal(error: PublicRefusal, account_deletion: impl FnOnce() -> Response) -> Response {
    use axum::response::IntoResponse;
    let status = match error {
        PublicRefusal::Status(status) => status,
        PublicRefusal::AccountDeletionInProgress => {
            let mut response = account_deletion();
            response.headers_mut().insert(
                axum::http::header::CACHE_CONTROL,
                axum::http::HeaderValue::from_static("private, no-store"),
            );
            return response;
        }
    };
    let code = relay_public_refusal_code(status.as_u16());
    (status, [(axum::http::header::CACHE_CONTROL, "private, no-store"),
        (axum::http::header::CONTENT_TYPE, "application/problem+json")],
        axum::Json(serde_json::json!({"type":"about:blank", "title":"Agent access unavailable",
            "status":status.as_u16(), "code":code, "detail":"Current authority does not permit routing this Agent operation."}))).into_response()
}

// formal: core — Apply the Agent read mapping to the exact observed lower error. | relay_public_access_policy::relay_read_failure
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
