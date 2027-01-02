//! Ask for missing consent only after the request has selected its actual target.
use axum::{extract::FromRequestParts, http::request::Parts, response::Response};
use layer2_core::{AgentId, SubjectId};
use std::{convert::Infallible, sync::Arc};

#[derive(Clone)]
pub struct HandleOwner(pub SubjectId);

/// Default managed key services shared by quota and initial consent guidance.
#[derive(Clone)]
pub struct CreationServices(pub Vec<layer2_core::ServiceId>);

pub enum Target<'a> {
    Create(&'a super::AgentLifecycleCreateRequest),
    Sandbox(&'a str, u32),
    Message(&'a AgentId),
}

#[async_trait::async_trait]
pub trait ServiceReview: Send + Sync {
    async fn slugs(
        &self,
        owner: &SubjectId,
        target: Target<'_>,
    ) -> Option<Vec<layer2_core::ServiceId>>;
    async fn refusal(&self, owner: &SubjectId, target: Target<'_>) -> Option<Response>;
}

pub struct Review(Option<(HandleOwner, Arc<dyn ServiceReview>)>);

impl<S: Send + Sync> FromRequestParts<S> for Review {
    type Rejection = Infallible;

    // formal: no decision — Pair the optional authentication evidence with the installed service reader.
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let owner = parts.extensions.get::<HandleOwner>().cloned();
        let service = parts.extensions.get::<Arc<dyn ServiceReview>>().cloned();
        Ok(Self(owner.zip(service)))
    }
}

impl Review {
    // formal: no decision — Forward the profile or inline request for a new Sandbox key.
    pub async fn check(self, target: Target<'_>) -> Option<Response> {
        let (owner, service) = self.0?;
        match &target {
            Target::Message(_) => return None,
            Target::Create(request)
                if request.workspace_id.is_some() || request.sandbox_id.is_some() =>
            {
                return None
            }
            _ => {}
        }
        service.refusal(&owner.0, target).await
    }
}

/// Consume the bounded body only after the decision to refuse the submission.
// formal: no decision — Decode the same route parameters and request shapes as the six submission handlers.
pub async fn requested(
    owner: &SubjectId,
    request: &mut axum::extract::Request,
) -> Option<Vec<layer2_core::ServiceId>> {
    let defaults = request.extensions().get::<CreationServices>().cloned();
    selected(owner, request)
        .await
        .filter(|services| !services.is_empty())
        .or_else(|| defaults.map(|services| services.0))
}

// formal: no decision — Decode only the refused request and preserve the verified resource owner.
async fn selected(
    owner: &SubjectId,
    request: &mut axum::extract::Request,
) -> Option<Vec<layer2_core::ServiceId>> {
    use axum::{
        body::{Body, Bytes},
        extract::{FromRequest, MatchedPath, Path},
        RequestExt,
    };
    let reader = request
        .extensions()
        .get::<Arc<dyn ServiceReview>>()?
        .clone();
    let route = request.extensions().get::<MatchedPath>()?.clone();
    if matches!(
        route.as_str(),
        "/api/v1/agents/{id}/input" | "/api/v2/agents/{agent_id}/responses"
    ) {
        let Path(id) = request.extract_parts::<Path<String>>().await.ok()?;
        return reader.slugs(owner, Target::Message(&AgentId(id))).await;
    }
    let (parts, body) = std::mem::take(request).with_limited_body().into_parts();
    *request = axum::extract::Request::from_parts(parts, Body::empty());
    let bytes = Bytes::from_request(axum::extract::Request::new(body), &())
        .await
        .ok()?;
    match route.as_str() {
        "/api/v1/agents" => {
            let create = serde_json::from_slice(&bytes).ok()?;
            reader.slugs(owner, Target::Create(&create)).await
        }
        "/api/v1/sandboxes" => {
            let body: super::instances_openapi_shapes::CreateSandboxRequest =
                serde_json::from_slice(&bytes).ok()?;
            let profile = body.sandbox_profile;
            reader
                .slugs(owner, Target::Sandbox(&profile.id, profile.revision))
                .await
        }
        "/api/v1/responses" | "/api/v2/responses" => {
            let body: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
            let conversation = body.get("conversation")?;
            let id = conversation
                .as_str()
                .or_else(|| conversation.get("id")?.as_str())?;
            reader
                .slugs(owner, Target::Message(&AgentId(id.to_owned())))
                .await
        }
        _ => None,
    }
}
