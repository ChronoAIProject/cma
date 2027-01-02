//! Ask for missing consent only after the request has selected its actual target.
use super::consent_routes::{
    review_route, submission_route, ReviewInput, ReviewRoute, ServiceRequest, Submission,
};
use axum::{
    extract::FromRequestParts,
    http::request::Parts,
    response::{IntoResponse, Response},
};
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

pub struct Review(Option<HandleOwner>, Option<Arc<dyn ServiceReview>>);

impl<S: Send + Sync> FromRequestParts<S> for Review {
    type Rejection = Infallible;

    // formal: no decision — Carry the owner and reader separately until the target is known.
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let owner = parts.extensions.get::<HandleOwner>().cloned();
        let service = parts.extensions.get::<Arc<dyn ServiceReview>>().cloned();
        Ok(Self(owner, service))
    }
}

impl Review {
    // formal: blocked — Consult the installed reader once for a new key and return its refusal before admission. | async, HTTP | Decided by rest::consent_routes::review_route. | consent_routes::only_new_keys_reach_the_installed_reader
    pub async fn check(self, target: Target<'_>) -> Option<Response> {
        let kind = match &target {
            Target::Message(_) => ServiceRequest::Message,
            Target::Sandbox(_, _) => ServiceRequest::Profile,
            Target::Create(request) => ServiceRequest::Creation {
                workspace: request.workspace_id.is_some(),
                sandbox: request.sandbox_id.is_some(),
            },
        };
        let action = review_route(ReviewInput::Check {
            owner: self.0.is_some(),
            reader: self.1.is_some(),
            target: kind,
        });
        match (action, self.0, self.1) {
            (ReviewRoute::Skip, _, _) => None,
            (ReviewRoute::Consult, Some(owner), Some(reader)) => {
                reader.refusal(&owner.0, target).await
            }
            _ => Some(super::AgentLifecycleProvisioningError::Unavailable.into_response()),
        }
    }
}

/// Consume the bounded body only after the decision to refuse the submission.
// formal: blocked — Read the selected target before falling back to creation defaults. | async, HTTP | Decided by rest::consent_routes::review_route and rest::consent_routes::submission_route. | consent_routes::refused_requests_read_one_target_before_defaulting
pub async fn requested(
    owner: &SubjectId,
    request: &mut axum::extract::Request,
) -> Option<Vec<layer2_core::ServiceId>> {
    let defaults = request.extensions().get::<CreationServices>().cloned();
    let services = selected(owner, request).await;
    match review_route(ReviewInput::Selected {
        count: services.as_ref().map(Vec::len),
    }) {
        ReviewRoute::Defaults => defaults.map(|services| services.0),
        ReviewRoute::Selected => services,
        _ => None,
    }
}

// formal: blocked — Read the matched path or bounded body before consulting the target reader. | async, HTTP | Decided by rest::consent_routes::submission_route. | consent_routes::refused_requests_read_one_target_before_defaulting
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
        .get::<Arc<dyn ServiceReview>>()
        .cloned();
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    let submission = submission_route(reader.is_some(), route);
    let reader = match (submission, reader) {
        (Submission::Unavailable, _) | (_, None) => return None,
        (Submission::Agent, Some(reader)) => {
            let Path(id) = request.extract_parts::<Path<String>>().await.ok()?;
            return reader.slugs(owner, Target::Message(&AgentId(id))).await;
        }
        (_, Some(reader)) => reader,
    };
    let (parts, body) = std::mem::take(request).with_limited_body().into_parts();
    *request = axum::extract::Request::from_parts(parts, Body::empty());
    let bytes = Bytes::from_request(axum::extract::Request::new(body), &())
        .await
        .ok()?;
    match submission {
        Submission::Create => {
            let create = serde_json::from_slice(&bytes).ok()?;
            reader.slugs(owner, Target::Create(&create)).await
        }
        Submission::Profile => {
            let body: super::instances_openapi_shapes::CreateSandboxRequest =
                serde_json::from_slice(&bytes).ok()?;
            let profile = body.sandbox_profile;
            reader
                .slugs(owner, Target::Sandbox(&profile.id, profile.revision))
                .await
        }
        Submission::Conversation => {
            let body: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
            let conversation = body.get("conversation")?;
            let id = conversation
                .as_str()
                .or_else(|| conversation.get("id")?.as_str())?;
            reader
                .slugs(owner, Target::Message(&AgentId(id.to_owned())))
                .await
        }
        Submission::Unknown | Submission::Agent | Submission::Unavailable => None,
    }
}
