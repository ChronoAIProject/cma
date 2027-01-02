//! Service review and consent instructions on the submission routes.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("consent_routes_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Submission {
    Unavailable,
    Create,
    Profile,
    Agent,
    Conversation,
    Unknown,
}

// Rule — Read the Agent from the two path routes. Decode creation, profile and conversation bodies only for their own submission paths.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures submission_route_rule(reader, path, result)
))]
pub fn submission_route(reader: bool, path: Option<&str>) -> Submission {
    let (true, Some(path)) = (reader, path) else {
        return Submission::Unavailable;
    };
    if path == "/api/v1/agents" {
        Submission::Create
    } else if path == "/api/v1/sandboxes" {
        Submission::Profile
    } else if path == "/api/v1/agents/{id}/input" || path == "/api/v2/agents/{agent_id}/responses" {
        Submission::Agent
    } else if path == "/api/v1/responses" || path == "/api/v2/responses" {
        Submission::Conversation
    } else {
        Submission::Unknown
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ServiceRequest {
    Creation { workspace: bool, sandbox: bool },
    Profile,
    Message,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReviewInput {
    Check {
        owner: bool,
        reader: bool,
        target: ServiceRequest,
    },
    Selected {
        count: Option<usize>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReviewRoute {
    Skip,
    Consult,
    Defaults,
    Selected,
}

// Rule — Consult a reader only with an owner and a new key target. For initial consent fall back to defaults on an absent or empty service list.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures review_route_rule(input, result)
))]
pub fn review_route(input: ReviewInput) -> ReviewRoute {
    use ReviewRoute::*;
    match input {
        ReviewInput::Check {
            owner,
            reader,
            target,
        } => {
            if !owner || !reader {
                return Skip;
            }
            match target {
                ServiceRequest::Profile
                | ServiceRequest::Creation {
                    workspace: false,
                    sandbox: false,
                } => Consult,
                _ => Skip,
            }
        }
        ReviewInput::Selected { count } => match count {
            None | Some(0) => Defaults,
            Some(_) => Selected,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Separator {
    None,
    Space,
    PeriodAndSpace,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ResponseEdit {
    Keep,
    Extend {
        separator: Separator,
        services: bool,
        insert_schema: bool,
    },
}

// Rule — Preserve response references and existing content. Only creation conflicts gain instructions about missing services.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures consent_response_rule(path, conflict, inline, empty, period, content, result)
))]
pub fn consent_response(
    path: &str,
    conflict: bool,
    inline: bool,
    empty: bool,
    period: bool,
    content: bool,
) -> ResponseEdit {
    let route = submission_route(true, Some(path));
    if !inline || matches!(route, Submission::Unknown) {
        return ResponseEdit::Keep;
    }
    let services = conflict && matches!(route, Submission::Create | Submission::Profile);
    let separator = if empty {
        Separator::None
    } else if period {
        Separator::Space
    } else {
        Separator::PeriodAndSpace
    };
    ResponseEdit::Extend {
        separator,
        services,
        insert_schema: !content,
    }
}
