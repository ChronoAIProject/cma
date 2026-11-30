use super::*;
use crate::auth::persistence::SecretValue;
use crate::sandbox::credential::OwnerTokenSource;
use layer2_core::sandbox::task_experience::TaskExperiencePolicy;

// Mirror production injection while limiting rollout authority to this fixture's owner.
pub(super) fn task_experience_policy() -> Arc<TaskExperiencePolicy> {
    Arc::new(
        serde_json::from_value(json!({
            "mode": "accounts", "accounts": ["owner"],
            "capabilities": ["task_home_admission", "desktop_enable"]
        }))
        .unwrap(),
    )
}

pub(super) struct PersonalAuthority;

#[async_trait::async_trait]
impl OrganizationAuthority for PersonalAuthority {
    async fn organization_context(
        &self,
        _: &layer2_core::Caller,
        _: &str,
        _: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        Err(MembershipError::NotMember)
    }

    async fn organization_choices(
        &self,
        _: &layer2_core::Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        Ok(vec![])
    }
}

pub(super) async fn authenticate_task_owner(
    axum::extract::State((owner, can_create)): axum::extract::State<(SubjectId, bool)>,
    mut request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    if request
        .headers()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        != Some(TEST_BEARER)
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let mut capabilities = vec![Capability::UseOwnSandboxes];
    if can_create {
        capabilities.push(Capability::CreateSandbox);
    }
    let authorization = Authorization::new(capabilities);
    let mut context = v2_tests::context(&owner);
    context.caller = layer2_core::Caller::new(owner.clone(), authorization.clone());
    request
        .extensions_mut()
        .insert(layer1_public::AuthenticatedSubject(owner));
    request.extensions_mut().insert(context);
    request
        .extensions_mut()
        .insert(layer1_public::DelegatedCredential::new(
            "local-task-owner".into(),
        ));
    request.extensions_mut().insert(authorization);
    Ok(next.run(request).await)
}

pub(super) struct LocalIdentity;

#[async_trait::async_trait]
impl OwnerTokenSource for LocalIdentity {
    async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
        Ok(Some(SecretValue::new("local-task-owner".into())))
    }
}
