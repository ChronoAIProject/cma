//! Admission of the exact home request and working directory for a numbered Open.

use crate::byte_sink::digest_matches;
use crate::provider_finality::digest;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("open_agent_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenAgentPlanAdmission {
    ReadDigest,
    Render,
    Refuse,
}

/// Rule — A canonical operation key admits hashing the original home request.
/// Render only if the stored digest and canonical Worktree path match.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures open_agent_plan_admission_result(operation, digests, directory, expected, action),
))]
pub fn open_agent_plan_admission(
    operation: &str,
    digests: Option<(&str, &str)>,
    directory: &str,
    expected: &str,
) -> OpenAgentPlanAdmission {
    use OpenAgentPlanAdmission::*;
    if !digest(operation) {
        return Refuse;
    }
    match digests {
        None => ReadDigest,
        Some((stored, computed)) if digest_matches(stored, computed) && directory == expected => {
            Render
        }
        Some(_) => Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NumberedOpenIdentity<'a> {
    pub operation: &'a str,
    pub slot: &'a str,
    pub previous_conversation: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupEnrollmentRequest<'a, Attachment> {
    Bypass,
    ReadDigest(&'a Attachment),
    ValidateOptions(&'a Attachment),
    Refuse,
}

/// Rule — A caller cannot preattach a capability. An installed source and
/// original request must agree with the numbered Open before options are read.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures startup_enrollment_request_result(preattached, source, expected, attachment, digests, step),
))]
pub fn startup_enrollment_request<'a, Attachment, Source: ?Sized, Capability>(
    preattached: Option<&Capability>,
    source: Option<&Source>,
    expected: NumberedOpenIdentity<'_>,
    attachment: Option<(NumberedOpenIdentity<'_>, &'a Attachment)>,
    digests: Option<(&str, &str)>,
) -> StartupEnrollmentRequest<'a, Attachment> {
    use StartupEnrollmentRequest::*;
    if preattached.is_some() {
        return Refuse;
    }
    let (Some(_), Some((observed, attachment))) = (source, attachment) else {
        return Bypass;
    };
    if observed.operation != expected.operation
        || !digest(expected.operation)
        || observed.slot != expected.slot
        || match (
            observed.previous_conversation,
            expected.previous_conversation,
        ) {
            (None, None) => false,
            (Some(observed), Some(expected)) => observed != expected,
            _ => true,
        }
    {
        return Refuse;
    }
    match digests {
        None => ReadDigest(attachment),
        Some((stored, computed)) if digest_matches(stored, computed) => ValidateOptions(attachment),
        Some(_) => Refuse,
    }
}
