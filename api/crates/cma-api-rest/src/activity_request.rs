//! Policy for projecting one Activity record into a request-scoped view.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("activity_request_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RequestActivity<'a> {
    pub actor: Option<&'a str>,
    pub expected_actor: Option<&'a str>,
    pub method: Option<&'a str>,
    pub route: Option<&'a [u8]>,
    pub channel: Option<&'a str>,
    pub status: Option<u16>,
    pub outcome_code: Option<&'a str>,
    pub unconfirmed_code: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OutcomeCodeEdit {
    Keep,
    Unconfirmed,
    Status(u16),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RequestActivityPlan {
    RefuseActor,
    ScrubAndRefuseMethod,
    ScrubAndPublish {
        keep_route: bool,
        keep_channel: bool,
        status: Option<u16>,
        outcome: OutcomeCodeEdit,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_activity_rule(facts, result)))]
pub fn request_activity_plan(facts: RequestActivity<'_>) -> RequestActivityPlan {
    let (Some(actor), Some(expected_actor)) = (facts.actor, facts.expected_actor) else {
        return RequestActivityPlan::RefuseActor;
    };
    if actor != expected_actor {
        return RequestActivityPlan::RefuseActor;
    }
    let Some(method) = facts.method else {
        return RequestActivityPlan::ScrubAndRefuseMethod;
    };
    if !(method == "GET"
        || method == "HEAD"
        || method == "POST"
        || method == "PUT"
        || method == "PATCH"
        || method == "DELETE")
    {
        return RequestActivityPlan::ScrubAndRefuseMethod;
    }
    let keep_route = match facts.route {
        Some(route) => route_template(route),
        None => false,
    };
    let keep_channel = match facts.channel {
        Some(channel) => {
            channel == "web"
                || channel == "api"
                || channel == "cli"
                || channel == "sdk"
                || channel == "service"
                || channel == "unknown"
        }
        None => false,
    };
    let status = match facts.status {
        Some(value) if (100..=599).contains(&value) => Some(value),
        _ => None,
    };
    let outcome = match facts.outcome_code {
        Some(code) if code != facts.unconfirmed_code => match status {
            Some(value) => OutcomeCodeEdit::Status(value),
            None => OutcomeCodeEdit::Unconfirmed,
        },
        _ => OutcomeCodeEdit::Keep,
    };
    RequestActivityPlan::ScrubAndPublish {
        keep_route,
        keep_channel,
        status,
        outcome,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == route_template_rule(route@)))]
fn route_template(route: &[u8]) -> bool {
    if route.is_empty() || route[0] != b'/' {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= route.len(),
            forall|i: int| 0 <= i < index ==> route_template_byte(#[trigger] route@[i]),
        decreases route.len() - index
    ))]
    while index < route.len() {
        let byte = route[index];
        if !(byte.is_ascii_alphanumeric()
            || matches!(byte, b'/' | b'{' | b'}' | b'*' | b'-' | b'.' | b'_'))
        {
            return false;
        }
        index += 1;
    }
    true
}

/// Refusal for another actor leaves the record untouched. Even a method refusal
/// for the correct actor must clear all operator-only fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    request_activity_rule(facts, result),
    (result is RefuseActor) ==> *final(context) == *old(context)
        && *final(request_id) == *old(request_id)
        && *final(actor_scope) == *old(actor_scope)
        && *final(credential_kind) == *old(credential_kind),
    !(result is RefuseActor) ==> final(context).is_none()
        && final(request_id).is_none()
        && final(actor_scope).is_none()
        && final(credential_kind).is_none()
))]
pub fn scrub_request_activity<C, S>(
    facts: RequestActivity<'_>,
    context: &mut Option<C>,
    request_id: &mut Option<S>,
    actor_scope: &mut Option<S>,
    credential_kind: &mut Option<S>,
) -> RequestActivityPlan {
    let plan = request_activity_plan(facts);
    if !matches!(plan, RequestActivityPlan::RefuseActor) {
        *context = None;
        *request_id = None;
        *actor_scope = None;
        *credential_kind = None;
    }
    plan
}

/// Apply the public route, channel and status to the actual request slots.
/// The adapter supplies the owned fallback for an unreviewed route.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures
    *final(route) == (if keep_route { *old(route) } else { unknown_route }),
    *final(channel) == (if keep_channel { *old(channel) } else { None }),
    *final(status) == visible_status
))]
pub fn publish_activity_fields<T>(
    route: &mut Option<T>,
    channel: &mut Option<T>,
    status: &mut Option<u16>,
    unknown_route: Option<T>,
    keep_route: bool,
    keep_channel: bool,
    visible_status: Option<u16>,
) {
    if !keep_route {
        *route = unknown_route;
    }
    if !keep_channel {
        *channel = None;
    }
    *status = visible_status;
}
