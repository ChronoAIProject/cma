//! Negotiated presentation policy, independent of provider receipt URLs.
use axum::http::HeaderMap;
use layer2_core::sandbox::{agent_io::AgentEventKind, AgentEventStreamAuthorization};

use super::{error::Error, shapes::EventItem};
use crate::replay_rules::{
    approval_character, approval_header, approval_inbox, approval_url, ApprovalEvent,
    ApprovalHeader, ApprovalOrigin, ApprovalProjection,
};

pub(super) const PREFERENCE: &str = "cma-external-approval-v1";

#[derive(Clone, Default)]
pub(super) struct ReviewOrigin(Option<String>);

impl ReviewOrigin {
    // formal: core — Validate the decoded origin and every original Unicode scalar before storing the canonical origin. | replay_rules::approval_url
    pub fn configured(value: &str) -> Self {
        let valid = url::Url::parse(value).ok().filter(|url| {
            approval_url(ApprovalOrigin {
                scheme: url.scheme(),
                host: url.host_str(),
                username: url.username(),
                password: url.password(),
                query: url.query(),
                fragment: url.fragment(),
                path: url.path(),
            }) && value.chars().all(approval_character)
        });
        Self(valid.map(|url| url.origin().ascii_serialization()))
    }
}

#[derive(Clone)]
pub(super) struct Preference {
    requested: bool,
    origin: ReviewOrigin,
    authorized: bool,
}

impl Preference {
    // formal: no decision — Preserve the original review authority, negotiated request and configured origin.
    pub fn new(
        requested: bool,
        origin: &ReviewOrigin,
        authority: &AgentEventStreamAuthorization,
    ) -> Self {
        Self {
            requested,
            origin: origin.clone(),
            authorized: authority.can_review_external_approval(),
        }
    }

    // formal: core — Use the configured inbox only for the negotiated and authorized approval event. | replay_rules::approval_inbox
    pub fn project(&self, items: &mut [EventItem]) -> Result<(), Error> {
        for item in items {
            let (event, inbox) = match &mut item.kind {
                Some(AgentEventKind::ExternalApprovalRequested { approve_url, .. }) => {
                    (ApprovalEvent::Requested, Some(approve_url))
                }
                Some(AgentEventKind::ExternalApprovalResolved { .. }) => {
                    (ApprovalEvent::Resolved, None)
                }
                _ => (ApprovalEvent::Other, None),
            };
            let replacement = match approval_inbox(
                self.requested,
                self.authorized,
                self.origin.0.as_deref(),
                event,
            ) {
                ApprovalProjection::Keep => continue,
                ApprovalProjection::Refuse => return Err(Error::ExternalApprovalCapability),
                ApprovalProjection::ShowInbox => self
                    .origin
                    .0
                    .as_ref()
                    .map(|origin| format!("{origin}/assistant/approvals")),
                ApprovalProjection::ClearInbox => None,
            };
            if let Some(inbox) = inbox {
                *inbox = replacement;
            }
        }
        Ok(())
    }

    // formal: core — Advertise only the selected capability and valid configured origin. | replay_rules::approval_header
    pub fn headers(&self, headers: &mut HeaderMap) {
        let action =
            match approval_header(self.requested, self.authorized, self.origin.0.as_deref()) {
                ApprovalHeader::Absent => return,
                ApprovalHeader::Observe => "none",
                ApprovalHeader::Review => "review",
            };
        headers.insert("preference-applied", PREFERENCE.parse().unwrap());
        headers.insert("cma-external-approval-action", action.parse().unwrap());
        if let Some(origin) = &self.origin.0 {
            if let Ok(origin) = origin.parse() {
                headers.insert("cma-approval-review-origin", origin);
            }
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod producer_tests;
