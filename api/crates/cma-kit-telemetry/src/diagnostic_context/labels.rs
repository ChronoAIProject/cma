#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("labels_spec.rs");

type Labels<'a> = (&'a str, &'a str, &'static str, &'static str);

// Rule — Provide the exact labels for an unattributed observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures default_label_rule(result)))]
pub fn default_labels() -> Labels<'static> {
    ("none", "none", "unattributed", "unspecified")
}

// Rule — Keep the scoped context unchanged and select the default only when the scope is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_context_rule(current, result)))]
pub fn scoped_context<T, E>(current: Result<T, E>) -> Option<T> {
    match current {
        Ok(context) => Some(context),
        Err(_) => None,
    }
}

// Rule — Preserve a registered HTTP method and matched route template, or use the fixed fallbacks, and label the worker and phase as request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_label_rule(method, template, result)))]
pub fn request_labels<'a>(method: &'a str, template: Option<&'a str>) -> Labels<'a> {
    let method = if method == "GET"
        || method == "POST"
        || method == "PUT"
        || method == "PATCH"
        || method == "DELETE"
        || method == "HEAD"
        || method == "OPTIONS"
    {
        method
    } else {
        "OTHER"
    };
    (
        method,
        template.unwrap_or("unmatched"),
        "request",
        "request",
    )
}
