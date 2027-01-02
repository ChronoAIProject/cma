//! Ask for missing consent only after the request has selected its actual target.
use axum::{extract::FromRequestParts, http::request::Parts, response::Response};
use layer2_core::{AgentId, SubjectId};
use std::{convert::Infallible, sync::Arc};

#[derive(Clone)]
pub struct HandleOwner(pub SubjectId);

pub enum Target<'a> {
    Create(&'a super::AgentLifecycleCreateRequest),
    Sandbox(&'a str, u32),
    Message(&'a AgentId),
}

#[async_trait::async_trait]
pub trait ServiceReview: Send + Sync {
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
    // formal: no decision — Forward a typed target and its request-scoped owner evidence.
    pub async fn check(self, target: Target<'_>) -> Option<Response> {
        let (owner, service) = self.0?;
        service.refusal(&owner.0, target).await
    }
}
