//! Subject-bound evidence for the personal Notifications inbox.

use cma_types::{resource_access::CredentialSource, SubjectId};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("notification_credential_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationCredentialClass {
    Browser,
    PersonalKey,
}

/// A credential validated for the mounted personal inbox and this subject.
#[derive(Clone)]
pub struct NotificationOwnerCredential {
    subject: SubjectId,
    class: NotificationCredentialClass,
}

impl NotificationOwnerCredential {
    // formal: no decision — Borrow the exact authenticated subject.
    pub fn subject(&self) -> &SubjectId {
        &self.subject
    }

    // formal: no decision — Copy the class selected by the credential plan.
    pub fn class(&self) -> NotificationCredentialClass {
        self.class
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum NotificationRequest {
    Read,
    Write,
}

// Rule — Select only the five exact method and matched-template pairs for the personal inbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures notification_request_rule(method, path, result)))]
#[doc(hidden)]
pub fn notification_request(method: &str, path: &str) -> Option<NotificationRequest> {
    if method == "GET" && (path == "/api/v1/notifications" || path == "/api/v1/notifications/{id}")
    {
        Some(NotificationRequest::Read)
    } else if (method == "PUT"
        && (path == "/api/v1/notifications/{id}/read"
            || path == "/api/v1/notifications/{id}/presentation"))
        || (method == "POST" && path == "/api/v1/notifications/read-all")
    {
        Some(NotificationRequest::Write)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[doc(hidden)]
pub enum NotificationCredentialPlan<'a, Browser> {
    Refuse,
    Attach(NotificationCredentialClass),
    RecheckBrowser(&'a Browser),
}

// Rule — Only a personal key or a verified same-subject browser can acquire inbox evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures notification_credential_plan_rule(
    request, subject, source, binding, forwarded, personal_key, browser, origin_allowed, plan,
)))]
#[doc(hidden)]
pub fn notification_credential_plan<'a, Time, Browser>(
    request: NotificationRequest,
    subject: &str,
    source: &CredentialSource<Time>,
    binding: bool,
    forwarded: bool,
    personal_key: Option<&str>,
    browser: Option<(&str, &str, &'a Browser)>,
    origin_allowed: bool,
) -> NotificationCredentialPlan<'a, Browser> {
    if binding || forwarded {
        return NotificationCredentialPlan::Refuse;
    }
    if matches!(source, CredentialSource::Independent { .. }) && personal_key.is_some() {
        return NotificationCredentialPlan::Attach(NotificationCredentialClass::PersonalKey);
    }
    match (source, browser) {
        (CredentialSource::Retained, Some((owner_subject, browser_subject, proof)))
            if subject == owner_subject && subject == browser_subject =>
        {
            match request {
                NotificationRequest::Read => {
                    NotificationCredentialPlan::Attach(NotificationCredentialClass::Browser)
                }
                NotificationRequest::Write if origin_allowed => {
                    NotificationCredentialPlan::RecheckBrowser(proof)
                }
                NotificationRequest::Write => NotificationCredentialPlan::Refuse,
            }
        }
        _ => NotificationCredentialPlan::Refuse,
    }
}

impl NotificationOwnerCredential {
    // formal: no decision — Store the subject and class supplied by the Auth adapter.
    pub(super) fn new(subject: SubjectId, class: NotificationCredentialClass) -> Self {
        Self { subject, class }
    }
}
