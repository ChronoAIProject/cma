//! Admission and observation rules for credential-scoped GitHub choices.

use super::inventory_rules::GitHubEvidenceState;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("choices_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitHubChoiceAdmission {
    Read,
    LimitExceeded,
    Unavailable,
}

// Rule — Only allowed rows from the exact catalog are inventory choices.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_choice_matches_result(catalog,actual,allowed,result)))]
pub fn github_choice_matches(catalog: &str, actual: Option<&str>, allowed: bool) -> bool {
    allowed && actual == Some(catalog)
}

// Rule — An over-limit inventory takes precedence over invalid choice IDs.
// Otherwise every eligible row requires one valid, unique identity observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_choice_admission_result(count,observations,result)))]
pub fn github_choice_admission(count: usize, observations: &[bool]) -> GitHubChoiceAdmission {
    if count > 12 {
        return GitHubChoiceAdmission::LimitExceeded;
    }
    if observations.len() != count {
        return GitHubChoiceAdmission::Unavailable;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant count <= 12, observations.len() == count, index <= count,
            forall|i:int| 0 <= i < index ==> #[trigger] observations@[i],
        decreases count - index,
    ))]
    while index < count {
        if !observations[index] {
            return GitHubChoiceAdmission::Unavailable;
        }
        index += 1;
    }
    GitHubChoiceAdmission::Read
}

// Rule — Either explicitly inactive observation takes precedence.
// Both inventory and key detail must establish activity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_inventory_state_result(listed,detail,result)))]
pub fn github_inventory_state(
    listed: Option<bool>,
    detail: GitHubEvidenceState,
) -> GitHubEvidenceState {
    match (listed, detail) {
        (Some(false), _) | (_, GitHubEvidenceState::Inactive) => GitHubEvidenceState::Inactive,
        (Some(true), GitHubEvidenceState::Active) => GitHubEvidenceState::Active,
        _ => GitHubEvidenceState::Unknown,
    }
}

// Rule — Optional account reads require the request, a valid catalog and
// exact active OAuth evidence from both observations.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_account_observation_result(requested,catalog_valid,state,result)))]
pub fn github_account_observation_allowed(
    requested: bool,
    catalog_valid: bool,
    state: GitHubEvidenceState,
) -> bool {
    requested && catalog_valid && matches!(state, GitHubEvidenceState::Active)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitHubChoiceSource {
    Personal,
    Organization,
    Unknown,
}

// Rule — An explicit personal or permitted organization observation maps to
// its exact inventory source; all remaining observations are unknown.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_choice_source_result(personal,organization,result)))]
pub fn github_choice_source(personal: bool, organization: bool) -> GitHubChoiceSource {
    if personal {
        GitHubChoiceSource::Personal
    } else if organization {
        GitHubChoiceSource::Organization
    } else {
        GitHubChoiceSource::Unknown
    }
}

// Rule — Only a credential supplied for this owner may pass through an open
// inventory deadline. The original credential is forwarded unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_inventory_credential_result(credential,before_deadline,result)))]
pub fn github_inventory_credential(
    credential: Option<&str>,
    before_deadline: bool,
) -> Option<&str> {
    if before_deadline {
        credential
    } else {
        None
    }
}
