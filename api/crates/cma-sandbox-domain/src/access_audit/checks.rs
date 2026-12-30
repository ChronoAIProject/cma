#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checks_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Header {
    pub sandbox_present: bool,
    pub created: Option<u64>,
    pub captured: Option<u64>,
    pub revision: u64,
    pub observations: usize,
}

// Rule — A historical audit needs an identified Sandbox, parsed timestamps, a storable revision, and a bounded nonempty list of observations.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures audit_header(header, max_shares, out)))]
pub fn valid_header(header: Header, max_shares: usize) -> bool {
    let limit = max_shares.saturating_add(2);
    header.sandbox_present
        && header.created.is_some()
        && header.captured.is_some()
        && header.revision <= i64::MAX as u64
        && header.observations > 0
        && header.observations <= limit
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Share {
    pub id_present: bool,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Basis {
    Independent,
    Binding {
        id_present: bool,
        generation: u64,
    },
    Recipient {
        subject_present: bool,
        share: Share,
    },
    Organization {
        issuer_present: bool,
        organization_present: bool,
        start: Option<u64>,
        end: Option<u64>,
        share: Option<Share>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Observation {
    pub has_capabilities: bool,
    pub grants_requested_capability: bool,
    pub basis: Basis,
}

// Rule — A share observation names an existing positive revision no later than the audit revision.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures audit_share(share, revision, out)))]
pub fn valid_share(share: &Share, revision: u64) -> bool {
    share.id_present && share.revision != 0 && share.revision <= revision
}

// Rule — Organization evidence records a forward interval whose age is at most the configured lifetime.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures audit_interval(start, end, max_age, out)))]
pub fn valid_interval(start: Option<u64>, end: Option<u64>, max_age: u64) -> bool {
    let (Some(start), Some(end)) = (start, end) else {
        return false;
    };
    end >= start && end - start <= max_age
}

// Rule — Each authority observation needs capabilities and the evidence required by its exact basis.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures audit_observation(observation, revision, max_age, out)))]
pub fn valid_observation(observation: &Observation, revision: u64, max_age: u64) -> bool {
    if !observation.has_capabilities {
        return false;
    }
    match &observation.basis {
        Basis::Independent => true,
        Basis::Binding {
            id_present,
            generation,
        } => *id_present && *generation > 0 && *generation <= i64::MAX as u64,
        Basis::Recipient {
            subject_present,
            share,
        } => *subject_present && valid_share(share, revision),
        Basis::Organization {
            issuer_present,
            organization_present,
            start,
            end,
            share,
        } => {
            *issuer_present
                && *organization_present
                && valid_interval(*start, *end, max_age)
                && match share {
                    None => true,
                    Some(share) => valid_share(share, revision),
                }
        }
    }
}

// Rule — Every observation must have valid evidence and the audit must contain a grant for its exact capability.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures audit_observations(observations@, revision, max_age, out)))]
pub fn valid_observations(observations: &[Observation], revision: u64, max_age: u64) -> bool {
    let mut granted = false;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= observations.len(),
            forall |i: int| 0 <= i < index ==> audit_observation(&observations@[i], revision, max_age, true),
            granted <==> exists |i: int| 0 <= i < index && (#[trigger] observations@[i]).grants_requested_capability,
        decreases observations.len() - index,
    ))]
    while index < observations.len() {
        let observation = &observations[index];
        if !valid_observation(observation, revision, max_age) {
            return false;
        }
        granted = granted || observation.grants_requested_capability;
        index += 1;
    }
    granted
}
