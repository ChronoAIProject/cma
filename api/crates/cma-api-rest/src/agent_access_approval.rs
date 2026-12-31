//! REST credential custody at the Agent service-access boundary.

use cma_types::SubjectId;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_access_approval_spec.rs");

/// Keep the exact credential if it has any bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures access_credential_rule(credential, result)))]
pub fn access_credential(credential: Option<&str>) -> Option<&str> {
    match credential {
        Some(value) if !value.is_empty() => Some(value),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AccessApproval<'a, S, G> {
    GitHub(G, &'a str),
    Signed(SubjectId, S),
    Direct(&'a str),
    Refused,
}

/// Select the evidence and dispatch for the submitted approval.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures access_approval_rule(github, signed, credential, subject, result)))]
pub fn access_approval<'a, S, G>(
    github: Option<G>,
    signed: Option<(SubjectId, S)>,
    credential: Option<&'a str>,
    subject: &SubjectId,
) -> AccessApproval<'a, S, G> {
    let credential = access_credential(credential);
    match (github, signed, credential) {
        (Some(choice), None, Some(credential)) => AccessApproval::GitHub(choice, credential),
        (None, Some((owner, evidence)), _) if owner.0.as_str() == subject.0.as_str() => {
            AccessApproval::Signed(owner, evidence)
        }
        (None, None, Some(credential)) => AccessApproval::Direct(credential),
        _ => AccessApproval::Refused,
    }
}

/// Each selected service identifier must occur exactly once in the submitted list.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == access_services_rule(services@)))]
pub fn access_services_distinct(services: &[String]) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= services.len(), access_service_prefix(services@, i as int),
        decreases services.len() - i
    ))]
    while i < services.len() {
        let mut j = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant j <= i < services.len(), access_service_prefix(services@, i as int),
                forall |k: int| 0 <= k < j ==> (#[trigger] services@[k])@ != services@[i as int]@,
            decreases i - j
        ))]
        while j < i {
            if services[j].as_str() == services[i].as_str() {
                return false;
            }
            j += 1;
        }
        i += 1;
    }
    true
}
