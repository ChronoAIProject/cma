//! Connect authentication to the public interface's existing HTTP contracts.

use async_trait::async_trait;
use axum::{
    extract::{FromRequestParts, OptionalFromRequestParts},
    http::{request::Parts, Extensions},
    response::{IntoResponse, Response},
};
use cma_auth::auth::http_projection::{
    HttpProjection, IdentityMarker, Refusal, ResourceCaller, RouteContract,
};
use cma_auth::SecretValue;
use layer1_public::{
    responses::v2,
    rest::{self, admin::runtime_switches, create_refusal, creation_outcomes, worker_credentials},
    AuthMethod, AuthenticatedCaller, AuthenticatedResourceCaller, AuthenticatedSubject,
    DelegatedCredential,
};
use layer2_core::Caller;

pub(crate) static PROJECTION: &dyn HttpProjection = &PublicProjection;

const ROUTES: RouteContract = RouteContract {
    control_receipt: v2::CONTROL_RECEIPT_PATH,
    creation_lookup: creation_outcomes::LOOKUP_PATH,
    worker_classifier: worker_credentials::WORKER_CLASSIFIER_PATH,
    runtime_projection: runtime_switches::PROJECTION_PATH,
    runtime_read_permission: runtime_switches::READ_PERMISSION,
    create_paths: &create_refusal::CREATE_PATHS,
    create_refusal_header: create_refusal::HEADER,
    create_refusal_value: create_refusal::NOT_ADMITTED,
};

struct PublicProjection;

#[async_trait]
impl HttpProjection for PublicProjection {
    // formal: no decision — Supply the static public route contract.
    fn routes(&self) -> &'static RouteContract {
        &ROUTES
    }

    // formal: open — Use the public runtime switch route matcher. | match_runtime_switch_route
    fn is_runtime_switch_route(&self, path: &str) -> bool {
        runtime_switches::matches_path(path)
    }

    // formal: open — Use the public Guild share route matcher. | match_guild_share_route
    fn is_guild_share_route(&self, path: &str) -> bool {
        rest::guild_shares_matches_path(path)
    }

    // formal: open — Use the public creation key parser. | match_covered_creation_key
    fn is_covered_creation_key(&self, key: &str) -> bool {
        creation_outcomes::is_covered_key(key)
    }

    // formal: no decision — Pass the response to the public cache header writer.
    fn make_runtime_switch_response_private(&self, response: &mut Response) {
        runtime_switches::private_response(response);
    }

    // formal: open — Attach the public extension corresponding to the verified marker. | attach_public_marker
    fn attach(&self, extensions: &mut Extensions, marker: IdentityMarker) {
        match marker {
            IdentityMarker::AccessReady => {
                extensions.insert(rest::account_quota::AccessReady);
            }
            IdentityMarker::HandleOwner(subject) => {
                extensions.insert(rest::personal_services::HandleOwner(subject));
            }
            IdentityMarker::Subject(subject) => {
                extensions.insert(AuthenticatedSubject(subject));
            }
            IdentityMarker::BindingKey(binding_id) => {
                extensions.insert(AuthMethod::BindingKey { binding_id });
            }
            IdentityMarker::Delegated(credential) => {
                extensions.insert(DelegatedCredential::new(credential));
            }
            IdentityMarker::GuildSharePerson(subject) => {
                extensions.insert(rest::GuildSharePerson::asserted(subject));
            }
            IdentityMarker::CreationLookup(subject) => {
                extensions.insert(creation_outcomes::AuthorizedLookup(subject));
            }
            IdentityMarker::RuntimeSwitchReader => {
                extensions.insert(runtime_switches::VerifiedRuntimeSwitchReader::new());
            }
            IdentityMarker::GatewayService(subject) => {
                extensions.insert(worker_credentials::VerifiedGatewayService::new(subject));
            }
        }
    }

    // formal: no decision — Remove the two ambient extensions on the proof-authorized path.
    fn clear_ambient_credential(&self, extensions: &mut Extensions) {
        extensions.remove::<DelegatedCredential>();
        extensions.remove::<AuthMethod>();
    }

    // formal: open — Preserve the public projection selected by the auth refusal. | project_auth_refusal
    fn refusal(&self, refusal: Refusal<'_>) -> Response {
        match refusal {
            Refusal::ControlReceiptAuthenticationRequired => v2::authentication_required(),
            Refusal::ControlReceiptUnavailable => v2::control_receipt_unavailable(),
            Refusal::CreationLookup(status) => creation_outcomes::problem(status),
            Refusal::Worker(status, code, detail) => {
                worker_credentials::failure(status, code, detail)
            }
            Refusal::AccountDeletion(error) => rest::account_deletion_problem(error),
            Refusal::SandboxBackendUnavailable => {
                rest::HttpProblem::SandboxBackendUnavailable.into_response()
            }
        }
    }

    // formal: no decision — Read only the service names of this refused request.
    async fn consent_services(
        &self,
        owner: &layer2_core::SubjectId,
        request: &mut axum::extract::Request,
    ) -> Option<Vec<layer2_core::ServiceId>> {
        rest::personal_services::requested(owner, request).await
    }

    // formal: open — Preserve the public optional caller extraction outcome. | extract_public_caller
    async fn caller(&self, parts: &mut Parts) -> Option<Caller> {
        <AuthenticatedCaller as OptionalFromRequestParts<()>>::from_request_parts(parts, &())
            .await
            .unwrap_or_else(|never| match never {})
            .map(|AuthenticatedCaller(caller)| caller)
    }

    // formal: open — Preserve the public resource caller and its rejection. | extract_public_resource_caller
    async fn resource_caller(&self, parts: &mut Parts) -> Result<ResourceCaller, Response> {
        <AuthenticatedResourceCaller as FromRequestParts<()>>::from_request_parts(parts, &())
            .await
            .map(resource_caller)
            .map_err(IntoResponse::into_response)
    }

    // formal: open — Preserve absent, valid and invalid resource caller outcomes. | extract_optional_public_resource_caller
    async fn optional_resource_caller(
        &self,
        parts: &mut Parts,
    ) -> Result<Option<ResourceCaller>, Response> {
        <AuthenticatedResourceCaller as OptionalFromRequestParts<()>>::from_request_parts(
            parts,
            &(),
        )
        .await
        .map(|caller| caller.map(resource_caller))
        .map_err(IntoResponse::into_response)
    }
}

// formal: no decision — Carry the context and transfer the owned, zeroizing credential.
fn resource_caller(value: AuthenticatedResourceCaller) -> ResourceCaller {
    ResourceCaller {
        context: value.context,
        credential: value
            .credential
            .map(|credential| SecretValue::new(credential.into_value())),
    }
}
