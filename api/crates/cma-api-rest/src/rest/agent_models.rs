//! Discover models using the owned Agent's admitted model service.
use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::header,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use layer2_core::{
    sandbox::{AgentLineage, AgentReadService, AgentStatus, Sandbox, SandboxStatus},
    AgentId,
};
use serde::Serialize;
use utoipa::ToSchema;

use super::instance_problem::InstanceProblem;
use crate::{AuthenticatedCaller, AuthenticatedResourceCaller, DelegatedCredential};

mod contract;
pub use contract::{AgentModelCatalogError, CatalogueSnapshot, ModelRuntimeStatus};
use contract::{CatalogueView, ModelDiscoveryProblem, ModelRuntimeView};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct AgentModelView {
    pub id: String,
    pub label: String,
    pub available: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AgentModelsView {
    pub models: Vec<AgentModelView>,
    pub catalogue: CatalogueView,
    pub runtime: ModelRuntimeView,
}

#[async_trait::async_trait]
pub trait AgentModelCatalog: Send + Sync {
    async fn models(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Vec<AgentModelView>, AgentModelCatalogError>;

    async fn discover(
        &self,
        sandbox: &Sandbox,
    ) -> Result<CatalogueSnapshot, AgentModelCatalogError> {
        self.models(sandbox).await.map(CatalogueSnapshot::fresh)
    }

    async fn revalidate(&self, _sandbox: &Sandbox) -> Result<(), AgentModelCatalogError> {
        Ok(())
    }
}

#[async_trait::async_trait]
pub trait AgentModelRuntimeSupport: Send + Sync {
    /// Observe explicit support from this exact bound runtime. Unknown is false.
    async fn supported(&self, sandbox: &Sandbox) -> bool;
    async fn checked_supported(
        &self,
        sandbox: &Sandbox,
    ) -> Result<bool, layer2_core::sandbox::RuntimeCapacityError> {
        Ok(self.supported(sandbox).await)
    }

    async fn observe(
        &self,
        sandbox: &Sandbox,
    ) -> Result<ModelRuntimeStatus, layer2_core::sandbox::RuntimeCapacityError> {
        Ok(if self.checked_supported(sandbox).await? {
            ModelRuntimeStatus::Supported
        } else {
            ModelRuntimeStatus::Unknown
        })
    }
}

#[derive(Clone)]
pub(crate) struct AgentModelsState {
    reads: Arc<AgentReadService>,
    catalog: Arc<dyn AgentModelCatalog>,
    support: Arc<dyn AgentModelRuntimeSupport>,
}

pub fn agent_models_router(
    reads: Arc<AgentReadService>,
    catalog: Arc<dyn AgentModelCatalog>,
    support: Arc<dyn AgentModelRuntimeSupport>,
) -> Router {
    Router::new()
        .route(
            "/api/v1/agents/{id}/models",
            get(list).layer(axum::middleware::from_fn(
                super::dependency_diagnostics::model_list,
            )),
        )
        .with_state(AgentModelsState {
            reads,
            catalog,
            support,
        })
}

#[utoipa::path(get, operation_id = "list_agent_models", path = "/api/v1/agents/{id}/models", tag = "agents",
    params(("id" = String, Path)), responses((status = 200, body = AgentModelsView),
    (status = 404, body = crate::rest::ProblemDocument),
    (status = 429, body = ModelDiscoveryProblem, content_type = "application/problem+json",
     headers(("Retry-After" = String))),
    (status = 503, body = ModelDiscoveryProblem, content_type = "application/problem+json")))]
pub(crate) async fn list(
    State(state): State<AgentModelsState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    Path(id): Path<String>,
) -> Result<
    (
        [(header::HeaderName, &'static str); 1],
        Json<AgentModelsView>,
    ),
    Response,
> {
    let id = AgentId(id);
    let read = if let Some(resource) = &resource {
        Some(
            state
                .reads
                .configuration_authorized(
                    &resource.context,
                    resource.credential.as_ref().map(DelegatedCredential::value),
                    &id,
                )
                .await
                .map_err(read_problem)?,
        )
    } else {
        None
    };
    let lineage = match &read {
        Some(read) => read.lineage.clone(),
        None => state
            .reads
            .lineage(&caller, &id)
            .await
            .map_err(read_problem)?,
    };
    check_readable(&lineage).map_err(IntoResponse::into_response)?;
    let (catalogue, observed_runtime) =
        tokio::join!(state.catalog.discover(&lineage.sandbox), async {
            if eligible(&lineage) {
                state.support.observe(&lineage.sandbox).await
            } else {
                Ok(ModelRuntimeStatus::Ineligible)
            }
        });
    let custody = if catalogue.is_ok() {
        state.catalog.revalidate(&lineage.sandbox).await
    } else {
        Ok(())
    };
    let current = match &read {
        Some(read) => state.reads.current_configuration_read(read).await,
        None => state.reads.lineage(&caller, &id).await,
    }
    .map_err(read_problem)?;
    check_readable(&current).map_err(IntoResponse::into_response)?;
    if !same_scope(&lineage, &current) {
        return Err(contract::authority_changed());
    }
    custody.map_err(contract::catalogue_problem)?;
    let catalogue = catalogue.and_then(|snapshot| {
        let view = snapshot.project()?;
        Ok((view, snapshot.models))
    });
    if let Err(
        error
        @ (AgentModelCatalogError::AuthorityDenied | AgentModelCatalogError::AuthorityUnknown),
    ) = catalogue
    {
        return Err(contract::catalogue_problem(error));
    }
    let observed_runtime = observed_runtime.map_err(contract::runtime_capacity)?;
    let runtime = if !eligible(&current) {
        ModelRuntimeStatus::Ineligible
    } else if !eligible(&lineage)
        || current.sandbox.runtime != lineage.sandbox.runtime
        || current.sandbox.lifecycle.home != lineage.sandbox.lifecycle.home
    {
        ModelRuntimeStatus::Unknown
    } else {
        observed_runtime
    };
    let (catalogue, mut models) = catalogue.map_err(contract::catalogue_problem)?;
    for model in &mut models {
        model.available = runtime == ModelRuntimeStatus::Supported;
    }
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(AgentModelsView {
            models,
            catalogue,
            runtime: ModelRuntimeView { status: runtime },
        }),
    ))
}

fn read_problem(error: layer2_core::sandbox::AgentReadError) -> Response {
    InstanceProblem::from(error).into_response()
}

fn availability(lineage: &AgentLineage) -> crate::model_lineage::ModelAvailability {
    crate::model_lineage::model_availability(
        lineage.agent.status == AgentStatus::Deleted,
        matches!(
            lineage.sandbox.status,
            SandboxStatus::Retiring | SandboxStatus::Retired
        ),
        matches!(
            lineage.agent.status,
            AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
        ),
        lineage.sandbox.status == SandboxStatus::Active,
        lineage.sandbox.lifecycle.checkpoint_capture.is_some(),
    )
}

fn check_readable(lineage: &AgentLineage) -> Result<(), InstanceProblem> {
    if availability(lineage) == crate::model_lineage::ModelAvailability::Hidden {
        return Err(InstanceProblem::AgentNotFound);
    }
    Ok(())
}

fn eligible(lineage: &AgentLineage) -> bool {
    availability(lineage) == crate::model_lineage::ModelAvailability::Probe
}

// formal: core — Read lineage identifiers and credential equality from the domain types. | model_lineage::same_model_lineage
fn same_scope(before: &AgentLineage, after: &AgentLineage) -> bool {
    use crate::model_lineage::{same_model_lineage, ModelLineage};

    fn identity(lineage: &AgentLineage) -> ModelLineage<'_> {
        ModelLineage {
            agent: &lineage.agent.id.0,
            agent_created: &lineage.agent.created_at,
            worktree: &lineage.agent.worktree_id.0,
            creation_worktree: &lineage.agent.creation_worktree_id().0,
            workspace: &lineage.agent.workspace_id.0,
            workspace_created: &lineage.workspace.created_at,
            sandbox: &lineage.sandbox.id.0,
            sandbox_created: &lineage.sandbox.created_at,
            owner: lineage.sandbox.owner.as_str(),
        }
    }

    same_model_lineage(
        identity(before),
        identity(after),
        before.sandbox.credential == after.sandbox.credential,
    )
}
