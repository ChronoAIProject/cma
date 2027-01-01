use super::*;
use layer2_core::sandbox::agent_environment::{
    AgentEnvironment, EnvironmentAvailability, EnvironmentFeature,
};

#[derive(Serialize, ToSchema)]
pub(crate) struct FeatureView {
    state: &'static str,
    reason: &'static str,
    scope: &'static str,
    writable: bool,
}

impl From<EnvironmentFeature> for FeatureView {
    fn from(value: EnvironmentFeature) -> Self {
        Self {
            state: match value.state {
                EnvironmentAvailability::Available => "available",
                EnvironmentAvailability::Unsupported => "unsupported",
                EnvironmentAvailability::NotEnabled => "not_enabled",
                EnvironmentAvailability::Forbidden => "forbidden",
                EnvironmentAvailability::TemporarilyUnavailable => "temporarily_unavailable",
            },
            reason: value.reason,
            scope: value.scope,
            writable: value.writable,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct EnvironmentView {
    agent_id: String,
    policy_revision: u64,
    runtime_incarnation: Option<String>,
    /// Earliest requested refresh, including pending capability observations.
    revalidate_at: Option<String>,
    /// Deadline for the access decision, independent of capability retries.
    access_revalidate_at: Option<String>,
    files: FeatureView,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_rename: Option<bool>,
    operation_output: FeatureView,
    browser: FeatureView,
    replay: FeatureView,
    control: FeatureView,
    /// Optional versioned, advisory Computer recovery projection.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    recovery: Option<serde_json::Value>,
}

impl From<AgentEnvironment> for EnvironmentView {
    fn from(value: AgentEnvironment) -> Self {
        Self {
            agent_id: value.agent_id,
            policy_revision: value.policy_revision,
            runtime_incarnation: value.runtime_incarnation,
            revalidate_at: value.revalidate_at,
            access_revalidate_at: value.access_revalidate_at,
            files: value.files.into(),
            file_rename: None,
            operation_output: value.operation_output.into(),
            browser: value.browser.into(),
            replay: value.replay.into(),
            control: value.control.into(),
            recovery: None,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct RecoveryQuery {
    #[serde(default)]
    computer_recovery: bool,
}

#[utoipa::path(get, path = "/api/v1/agents/{id}/environment", tag = "agents",
    params(("id" = String, Path), ("computer_recovery" = Option<bool>, Query)), responses((status = 200, body = EnvironmentView)))]
pub(super) async fn read(
    State(service): State<Arc<AgentEnvironmentService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(id): Path<String>,
    Query(query): Query<RecoveryQuery>,
) -> Result<Json<EnvironmentView>, FileProblem> {
    let id = AgentId(id);
    let environment = service.environment(&caller, context(&resource), credential(&resource), &id);
    let recovery = async {
        if query.computer_recovery {
            service.files()
                .describe_computer_for_user(&caller, context(&resource), credential(&resource), &id, service.as_ref())
                .await
        } else {
            Ok(None)
        }
    };
    let (environment, recovery) = tokio::join!(environment, recovery);
    let mut view = EnvironmentView::from(environment?);
    view.file_rename = (service.files().file_rename_enabled() && view.files.writable).then_some(true);
    match recovery {
        Ok(Some(plan))
            if plan.runtime_incarnation == view.runtime_incarnation
                && plan.permission_revision == view.policy_revision =>
        {
            view.recovery = Some(serde_json::to_value(plan).map_err(|_| {
                layer2_core::sandbox::agent_filesystem::AgentFileError::Unavailable
            })?);
        }
        Err(error) => {
            tracing::debug!(
                category = if matches!(
                    error,
                    layer2_core::sandbox::agent_filesystem::AgentFileError::Unavailable
                ) {
                    "unavailable"
                } else {
                    "authority_refused"
                },
                "Computer recovery projection omitted"
            );
        }
        _ => {}
    }
    Ok(Json(view))
}
