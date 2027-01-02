//! Assemble public interface contracts and apply their shared authentication.
use utoipa::OpenApi as _;
#[path = "capacity.rs"]
mod capacity;
#[path = "create_refusal.rs"]
mod create_refusal;
#[path = "person_access.rs"]
mod person_access;

pub(super) const OWNER_LINKS: &str = r#"### Owner links for direct personal Agent Keys

A key with Sandbox use permission (`cma:sandbox:use`) can request links for its own
owner, including from a Sandbox. Links confer no access. `GET /auth/session` can
return `model_credits_management_url`, the configured billing page.

Service authorization also needs the owner's current CMA sign-in with Sandbox use
permission. Ask the owner to sign in again and check access on `account_changed`.

1. `GET /auth/service-authorization` returns `owner` and account-wide `status`
   (`authorized`, `partial`, `expired`, `not_granted` or `unknown`). Show the owner
   `management_url` when present. If `management_access` is `unsupported_credential`,
   CMA cannot verify consent with the held sign-in.
2. To request or renew access, send JSON to `POST /auth/service-authorization/start`,
   for example `{"target":{"type":"agent","id":"<agent_id>"}}`. Use a permitted
   `ConnectionTarget`. To request only the skills catalog for an owned Agent, include
   `"purpose":"skill_catalog"`. The key receives only `status` and a CMA `owner_url`.
   Show this link to the owner. Only the signed-in owner's explicit confirmation
   after reviewing the services starts consent. The key cannot choose a return URL.
   The link is a reusable review page. It has no expiry and does not end with the key.
   Each confirmation starts its own consent attempt, which works once within 10 minutes.
3. To follow the same request, repeat the POST with the same target and purpose and
   include the previous `owner_url` unchanged in the JSON. Omitting it checks the
   current selection. On 409 `authorization_changed`, request a fresh review.
   Only `authorized` confirms all requested services. `authorization_required` means
   at least one is missing. `unknown` or 503 `authorization_unknown` leaves the
   result unverified. Consent alone does not update existing Sandbox keys."#;

#[derive(utoipa::OpenApi)]
#[openapi(
    paths(
        super::super::agent_original_request::read,
        super::super::agent_reply_preview::read,
    ),
    components(schemas(
        super::super::agent_original_request::OriginalRequestResponse,
        super::super::agent_original_request::OriginalRequestView,
        super::super::agent_original_request::OriginalRequestSource,
        super::super::agent_reply_preview::ReplyPreviewResponse,
        super::super::agent_reply_preview::AssistantReplyPreviewView,
    ))
)]
struct AgentHistoryReads;

/// Assemble the resource schema with the public protocol fragments in serving order.
pub fn assemble(
    terminal: utoipa::openapi::OpenApi,
    responses: utoipa::openapi::OpenApi,
    agui: utoipa::openapi::OpenApi,
    agent_v2: utoipa::openapi::OpenApi,
) -> utoipa::openapi::OpenApi {
    let mut document = super::ApiDoc::openapi();
    document.merge(terminal);
    document.merge(AgentHistoryReads::openapi());
    let description = document.info.description.get_or_insert_with(String::new);
    if !description.is_empty() {
        description.push_str("\n\n");
    }
    description.push_str(OWNER_LINKS);
    document
        .extensions
        .get_or_insert_with(Default::default)
        .insert("x-cma-task-repository".into(), serde_json::json!(true));
    document
        .extensions
        .get_or_insert_with(Default::default)
        .insert("x-cma-task-templates-v1".into(), serde_json::json!(true));
    document
        .extensions
        .get_or_insert_with(Default::default)
        .insert("x-cma-task-templates-v2".into(), serde_json::json!(true));
    document
        .extensions
        .get_or_insert_with(Default::default)
        .insert("x-cma-website-template-v3".into(), serde_json::json!(true));
    document
        .extensions
        .get_or_insert_with(Default::default)
        .insert("x-cma-agent-title-mode".into(), serde_json::json!(true));
    document.merge(super::super::agent_capacity_recovery::document());
    document.merge(super::super::agent_retained_output::document());
    document.merge(super::super::resource_revocations::document());
    document.merge(super::super::admin::admission::document());
    document.merge(super::admin_runtime::AdminRuntimeApi::openapi());
    document.merge(super::super::admin::spend::document());
    document.merge(super::super::admin::runtime_switches::document());
    document.merge(super::super::account_deletion::document());
    document.merge(super::super::account_quota::AccountQuotaApi::openapi());
    document.merge(super::super::legal_consent::document());
    document.merge(super::super::privacy_export::document());
    document.merge(super::super::browser_telemetry::document());
    document.merge(super::super::signed_deliveries::document());
    document.merge(super::super::documents::document());
    document.merge(super::super::notifications::document());
    document.merge(super::super::notifications::inbox::document());
    document.merge(super::super::guild_shares::document());
    document.merge(super::super::desktop_creation::document());
    document.merge(super::super::agent_filesystem::browser::document());
    document.merge(super::super::agent_filesystem::browser_control::document());
    document.merge(super::super::answer_deliverables::AnswerDeliverablesApi::openapi());
    document.merge(super::super::message_feedback::document());
    document.merge(crate::rest::sandbox_capacity::document());
    document.merge(crate::rest::sandbox_usage::document());
    document.merge(crate::rest::sandbox_metrics::document());
    document.merge(crate::rest::sandbox_retained_recovery::document());
    document.merge(crate::rest::runtime_canary::document());
    document.merge(crate::rest::retained_runtime_transition::document());
    document.merge(crate::rest::sandbox_commands::document());
    document.merge(crate::rest::bindings::preparation::document());
    document.merge(crate::rest::bindings::inspection::document());
    document.merge(crate::rest::bindings::reset::document());
    document.merge(crate::rest::binding_media::document());
    document.merge(crate::rest::worker_credentials::document());
    document.merge(crate::rest::agent_provider_associations::document());
    document.merge(responses);
    document.merge(agui);
    document.merge(agent_v2);
    document.merge(crate::rest::repository_connection_facts::document());
    document
        .extensions
        .get_or_insert_with(Default::default)
        .insert(
            "x-cma-browser-repository-access-projection".into(),
            serde_json::json!({
                "method": "POST",
                "path": "/auth/connections/repository-access",
                "schema": {"$ref": "#/components/schemas/RepositoryAccessProjection"}
            }),
        );
    super::identity::secure_operations(&mut document);
    capacity::describe(&mut document);
    create_refusal::describe(&mut document);
    person_access::describe(&mut document);
    document
}
