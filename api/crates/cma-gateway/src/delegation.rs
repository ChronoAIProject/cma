use crate::rules::{
    canonical_route_segment, creation_owner_allowed, delegated_request_allowed,
    personal_creation_route,
};
use axum::http::Method;
use layer2_core::{bots::BotError, resource_access::ResourceOwner};

/// Match canonical local routes only. Neither headers nor proxy/auth/admin
/// destinations can be selected by the model. Existing handlers enforce access.
// formal: blocked — The decoded route allowlist and method table still require a contract; the key and segment rules have their own proofs. | delegated_mutation_requires_graphic_key_and_exact_local_route
pub fn validate(method: &Method, target: &str, key: Option<&str>) -> Result<(), BotError> {
    if target.len() > 4096 || target.chars().any(char::is_control) || target.contains(['#', '\\']) {
        return Err(refused());
    }
    let (path, _) = target.split_once('?').unwrap_or((target, ""));
    let parts = path.split('/').collect::<Vec<_>>();
    if !parts
        .iter()
        .skip(1)
        .all(|part| canonical_route_segment(part.as_bytes()))
    {
        return Err(refused());
    }
    let read = method == Method::GET;
    let post = method == Method::POST;
    let update = method == Method::PUT;
    let delete = method == Method::DELETE;
    let allowed = match parts.as_slice() {
        ["", "api", "v1", "organizations"] => read,
        ["", "api", "v1", "sandboxes"] => read || post,
        ["", "api", "v1", "sandboxes", _] => read || delete,
        ["", "api", "v1", "sandboxes", _, "workspaces"] => read || post,
        ["", "api", "v1", "sandboxes", _, "commands" | "pause" | "revive"] => post,
        ["", "api", "v1", "sandboxes", _, "events"] => read,
        ["", "api", "v1", "sandbox-commands", _] => read,
        ["", "api", "v1", "workspaces", _] => read || delete,
        ["", "api", "v1", "workspaces", _, "agents"] => post,
        ["", "api", "v1", "workspaces", _, "worktrees"] => read,
        ["", "api", "v1", "worktrees", _] => read,
        ["", "api", "v1", "agents"] => read,
        ["", "api", "v1", "agents", _] => read || delete,
        ["", "api", "v1", "agent-profiles" | "workspace-profiles" | "sandbox-profiles" | "event-worker-profiles"] => {
            read || post
        }
        ["", "api", "v1", "agent-profiles" | "workspace-profiles" | "sandbox-profiles" | "event-worker-profiles", _] => {
            read || update
        }
        ["", "api", "v1", "agent-profiles" | "workspace-profiles" | "sandbox-profiles", _, "revisions"] => {
            read || post
        }
        ["", "api", "v1", "agent-profiles" | "workspace-profiles" | "sandbox-profiles" | "event-worker-profiles", _, "revisions", _] => {
            read
        }
        ["", "api", "v1", "agent-profiles" | "workspace-profiles" | "sandbox-profiles", _, "retire"] => {
            post
        }
        ["", "api", "v1", "profile-authoring", "bounds" | "services" | "skills"] => read,
        ["", "api", "v1", "marketplace", _] | ["", "api", "v1", "marketplace", _, _] => read,
        ["", "api", "v1", "marketplace", _, _, "fork"] => post,
        ["", "api", "v2", "responses"] => post,
        ["", "api", "v2", "responses" | "commands" | "conversations", _] => read,
        ["", "api", "v2", "conversations", _, "items"] => read,
        ["", "api", "v2", "agents", _, "responses"] => post,
        ["", "api", "v2", "agents", _, "responses", _, "controls" | "queued-cancellation"] => {
            read || post
        }
        _ => false,
    };
    if !delegated_request_allowed(
        read,
        allowed,
        key.is_some(),
        key.map_or(0, str::len),
        key.is_some_and(|v| v.bytes().all(|b| b.is_ascii_graphic())),
    ) {
        return Err(refused());
    }
    Ok(())
}
// formal: no decision — Construct the fixed delegated-operation refusal.
fn refused() -> BotError {
    BotError::Invalid("This operation is not available through delegated CMA access; mutations require an idempotency key.".into())
}

/// These legacy creation handlers infer personal ownership from the caller.
/// Organization membership must never silently create a personal resource.
// formal: blocked — The HTTP/resource conversion and error text need a contract; the route and ownership decisions have proofs. | delegated_organization_creation_refuses_only_personal_creation_paths
pub fn validate_owner(
    method: &Method,
    target: &str,
    owner: &ResourceOwner,
) -> Result<(), BotError> {
    if method != Method::POST || !matches!(owner, ResourceOwner::Organization { .. }) {
        return Ok(());
    }
    let path = target.split('?').next().unwrap_or_default();
    let parts: Vec<_> = path.split('/').collect();
    if !creation_owner_allowed(
        method == Method::POST,
        matches!(owner, ResourceOwner::Organization { .. }),
        personal_creation_route(&parts),
    ) {
        return Err(BotError::Invalid(
            "This creation operation supports personal ownership only. Organization Bot creation requires the Bot setup action.".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn organization_creation_refusal_preserves_personal_and_query_handling() {
        let subject = layer2_core::SubjectId::new("fixture");
        let organization = ResourceOwner::Organization {
            subject: subject.clone(),
        };
        let person = ResourceOwner::Person { subject };
        let path = "/api/v1/sandboxes?organization=fixture";
        assert_eq!(
            validate_owner(&Method::POST, path, &organization),
            Err(BotError::Invalid("This creation operation supports personal ownership only. Organization Bot creation requires the Bot setup action.".into()))
        );
        assert_eq!(validate_owner(&Method::POST, path, &person), Ok(()));
        assert_eq!(validate_owner(&Method::GET, path, &organization), Ok(()));
        assert_eq!(
            validate_owner(
                &Method::POST,
                "/api/v1/sandboxes/sbx_one/workspaces",
                &organization
            ),
            Ok(())
        );
    }
    #[test]
    fn ordinary_operations_are_bounded_and_require_mutation_identity() {
        for path in [
            "/api/v1/sandboxes?organization=org-a",
            "/api/v1/agents/agt_one",
            "/api/v2/responses/resp_one",
        ] {
            assert!(validate(&Method::GET, path, None).is_ok());
        }
        assert!(validate(
            &Method::POST,
            "/api/v1/workspaces/wks_one/agents",
            Some("create-one")
        )
        .is_ok());
        assert!(validate(&Method::POST, "/api/v1/workspaces/wks_one/agents", None).is_err());
    }
    #[test]
    fn authority_routes_and_encoded_or_external_destinations_are_never_forwarded() {
        for path in [
            "https://other.test/api/v1/sandboxes",
            "//other.test/api/v1/sandboxes",
            "/api/v1/admin/settings",
            "/api/v1/cmaeg/bindings",
            "/api/v1/agent-delegations/operations",
            "/api/v2/agents/agt_one/responses/resp_one/send-now",
            "/auth/logout",
            "/api/v1/sandboxes/%2e%2e/admin",
            "/api/v1/sandboxes/../admin",
            "/api/v1/sandboxes//x",
            "/api/v1/sandboxes/x#y",
            "/api/v1/bots",
        ] {
            assert!(validate(&Method::GET, path, None).is_err(), "{path}");
            assert!(
                validate(&Method::POST, path, Some("key")).is_err(),
                "{path}"
            );
        }
    }
}
