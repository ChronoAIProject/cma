#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("reclaimer_capture_scope_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReclaimerLabels<'a> {
    pub sandbox: Option<&'a str>,
    pub creator: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReclaimerCaptureScope {
    Qualified,
    ScopeChanged,
    MissingLabels,
    ProviderIdChanged,
    CreatorChanged,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclaimer_capture_scope_rule(
    target, expected_creator, observed_name, observed_namespace, labels, result
)))]
pub fn reclaimer_capture_scope(
    target: (&str, &str),
    expected_creator: Option<&str>,
    observed_name: Option<&str>,
    observed_namespace: Option<&str>,
    labels: Option<ReclaimerLabels<'_>>,
) -> ReclaimerCaptureScope {
    if observed_name != Some(target.0) || observed_namespace != Some(target.1) {
        return ReclaimerCaptureScope::ScopeChanged;
    }
    let Some(labels) = labels else {
        return ReclaimerCaptureScope::MissingLabels;
    };
    if labels.sandbox != Some(target.0) {
        return ReclaimerCaptureScope::ProviderIdChanged;
    }
    if let Some(creator) = expected_creator {
        if labels.creator != Some(creator) {
            return ReclaimerCaptureScope::CreatorChanged;
        }
    }
    ReclaimerCaptureScope::Qualified
}
