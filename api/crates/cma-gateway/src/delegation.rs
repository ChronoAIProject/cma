use crate::rules::delegated_admission::{
    delegated_admission, delegated_owner, delegated_verb, HttpVerb,
};
use axum::http::Method;
use layer2_core::{bots::BotError, resource_access::ResourceOwner};

/// Match canonical local routes only. Neither headers nor proxy/auth/admin
/// destinations can be selected by the model. Existing handlers enforce access.
// Proof open — HTTP Method and std str splitting supply projected inputs to the checked target and permission rules.
pub fn validate(method: &Method, target: &str, key: Option<&str>) -> Result<(), BotError> {
    if target.len() > 4096 {
        return Err(refused());
    }
    let path = target.split_once('?').map_or(target, |(path, _)| path);
    let parts: Vec<_> = path.split('/').collect();
    if delegated_admission(delegated_verb(method.as_str()), target, &parts, key) {
        Ok(())
    } else {
        Err(refused())
    }
}
// formal: no decision — Construct the fixed delegated-operation refusal.
fn refused() -> BotError {
    BotError::Invalid("This operation is not available through delegated CMA access; mutations require an idempotency key.".into())
}

/// These legacy creation handlers infer personal ownership from the caller.
/// Organization membership must never silently create a personal resource.
// Proof open — HTTP Method and ResourceOwner projection and BotError conversion wrap the checked creation policy.
pub fn validate_owner(
    method: &Method,
    target: &str,
    owner: &ResourceOwner,
) -> Result<(), BotError> {
    let method = delegated_verb(method.as_str());
    let organization = matches!(owner, ResourceOwner::Organization { .. });
    if !organization || !matches!(method, HttpVerb::Post) {
        return Ok(());
    }
    let path = target.split_once('?').map_or(target, |(path, _)| path);
    let parts: Vec<_> = path.split('/').collect();
    if delegated_owner(method, organization, target, &parts) {
        Ok(())
    } else {
        Err(BotError::Invalid(
            "This creation operation supports personal ownership only. Organization Bot creation requires the Bot setup action.".into(),
        ))
    }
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
