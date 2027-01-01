//! Decide attachment order, reservation eviction and receipt reuse on the original observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("attachment_order_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ATTACHMENT_OPERATION_HISTORY: usize = 128;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Debug)]
pub enum AttachmentDomain {
    Agent,
    Sandbox,
}

impl AttachmentDomain {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures other_attachment_domain_rule(self, result)))]
    pub fn other(self) -> Self {
        match self {
            Self::Agent => Self::Sandbox,
            Self::Sandbox => Self::Agent,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Eq, PartialEq, Debug)]
pub enum IssuanceRoute {
    Allow,
    Refuse,
    ObserveEviction,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures attachment_issuance_rule(origin, latest, issued, forgotten, length, route)))]
pub fn attachment_issuance(
    origin: u64,
    latest: u64,
    issued: bool,
    forgotten: u64,
    length: usize,
) -> IssuanceRoute {
    if origin < latest || issued {
        IssuanceRoute::Allow
    } else if origin <= forgotten {
        IssuanceRoute::Refuse
    } else if length < ATTACHMENT_OPERATION_HISTORY {
        IssuanceRoute::Allow
    } else {
        IssuanceRoute::ObserveEviction
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct EvictionObservation {
    pub domain: AttachmentDomain,
    pub origin: u64,
    pub sequence: u64,
    pub accepted: Option<(u64, u64)>,
    pub pending: bool,
    pub latest: (u64, u64),
    pub active: usize,
    pub invalidates_link: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_eviction_eligible_rule(row, domain, origin, result)))]
pub fn attachment_eviction_eligible(
    row: EvictionObservation,
    domain: AttachmentDomain,
    origin: u64,
) -> bool {
    let same_domain = matches!((row.domain, domain), (AttachmentDomain::Agent, AttachmentDomain::Agent) | (AttachmentDomain::Sandbox, AttachmentDomain::Sandbox));
    let accepted = matches!(row.accepted, Some((origin, sequence)) if origin == row.origin && sequence == row.sequence);
    let latest = row.latest.0 == row.origin && row.latest.1 == row.sequence;
    (!same_domain || row.origin < origin)
        && !accepted
        && (!row.pending || !latest)
        && row.active == 0
        && !row.invalidates_link
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_order_before_rule(left, right, result)))]
pub fn attachment_order_before(left: (u64, u64), right: (u64, u64)) -> bool {
    left.0 < right.0 || (left.0 == right.0 && left.1 < right.1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_eviction_before_rule(left, right, domain, result)))]
pub fn attachment_eviction_before(
    left: EvictionObservation,
    right: EvictionObservation,
    domain: AttachmentDomain,
) -> bool {
    let left_same = matches!((left.domain, domain), (AttachmentDomain::Agent, AttachmentDomain::Agent) | (AttachmentDomain::Sandbox, AttachmentDomain::Sandbox));
    let right_same = matches!((right.domain, domain), (AttachmentDomain::Agent, AttachmentDomain::Agent) | (AttachmentDomain::Sandbox, AttachmentDomain::Sandbox));
    if left_same != right_same {
        left_same
    } else {
        attachment_order_before((left.origin, left.sequence), (right.origin, right.sequence))
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures attachment_eviction_candidate_rule(rows@, domain, origin, found)))]
pub fn attachment_eviction_candidate(
    rows: &[EvictionObservation],
    domain: AttachmentDomain,
    origin: u64,
) -> Option<usize> {
    let mut best: Option<usize> = None;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= rows@.len(), match best { Some(index) => index < i, None => true },
            best == eviction_choice(rows@, domain, origin, i as int, false),
        decreases rows@.len() - i,
    ))]
    while i < rows.len() {
        let row = rows[i];
        if attachment_eviction_eligible(row, domain, origin) {
            if match best {
                None => true,
                Some(best) => attachment_eviction_before(row, rows[best], domain),
            } {
                best = Some(i);
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(eviction_choice, 2);
            assert(best == eviction_choice(rows@, domain, origin, i as int + 1, false));
        }
        i += 1;
    }
    best
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures attachment_order_advances_rule(order, latest, fence, authority, allowed)))]
pub fn attachment_order_advances(
    order: (u64, u64),
    latest: (u64, u64),
    fence: u64,
    authority: u64,
) -> bool {
    attachment_order_before(latest, order) && fence >= authority
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_renewal_rule(fence, authority, result)))]
pub fn attachment_renewal(fence: u64, authority: u64) -> (bool, u64) {
    (fence > authority, fence.max(authority))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SettledObservation<'a> {
    pub boot: &'a str,
    pub operation: &'a str,
    pub origin: u64,
    pub sequence: u64,
    pub latest: (u64, u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_settled_rule(rows@, boot, operation, result)))]
pub fn attachment_is_settled(rows: &[SettledObservation<'_>], boot: &str, operation: &str) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= rows@.len(),
            forall |j: int| 0 <= j < i ==> !settled_row(#[trigger] rows@[j], boot, operation),
        decreases rows@.len() - i,
    ))]
    while i < rows.len() {
        let row = rows[i];
        if row.boot == boot
            && row.operation == operation
            && !attachment_order_before(row.latest, (row.origin, row.sequence))
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(settled_row(rows@[i as int], boot, operation));
                assert(exists |j: int| 0 <= j < rows@.len() && settled_row(#[trigger] rows@[j], boot, operation));
            }
            return true;
        }
        i += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_open_domain_rule(sandbox, agent, result)))]
pub fn attachment_open_domain(sandbox: bool, agent: bool) -> Option<AttachmentDomain> {
    if sandbox {
        Some(AttachmentDomain::Sandbox)
    } else if agent {
        Some(AttachmentDomain::Agent)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_proof_needed_rule(selected, domain, cached, link, result)))]
pub fn attachment_proof_needed(
    selected: Option<AttachmentDomain>,
    domain: AttachmentDomain,
    cached: bool,
    link: Option<Option<AttachmentDomain>>,
) -> bool {
    match (selected, domain) {
        (Some(AttachmentDomain::Agent), AttachmentDomain::Sandbox)
        | (Some(AttachmentDomain::Sandbox), AttachmentDomain::Agent) => return true,
        (None, _) if cached => return true,
        _ => (),
    }
    match (link, domain) {
        (None, _) | (Some(Some(AttachmentDomain::Agent)), AttachmentDomain::Agent)
        | (Some(Some(AttachmentDomain::Sandbox)), AttachmentDomain::Sandbox) => false,
        (Some(_), _) => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Eq, PartialEq, Debug)]
pub enum NewIssue {
    Stale,
    Insert,
    EvictThenInsert,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures attachment_new_issue_rule(origin, latest, length, route)))]
pub fn attachment_new_issue(origin: u64, latest: u64, length: usize) -> NewIssue {
    if origin < latest {
        NewIssue::Stale
    } else if length == ATTACHMENT_OPERATION_HISTORY {
        NewIssue::EvictThenInsert
    } else {
        NewIssue::Insert
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_forgotten_rule(agent, sandbox, result)))]
pub fn attachment_forgotten(agent: u64, sandbox: u64) -> bool {
    agent != 0 || sandbox != 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures attachment_confirmation_rule(pending, proof, allowed)))]
pub fn attachment_confirmation_allowed(pending: u64, proof: u64) -> bool {
    pending <= proof
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_invalidation_rule(invalidated_link, result)))]
pub fn attachment_invalidation_cleared(invalidated_link: Option<u64>) -> bool {
    invalidated_link.is_some()
}
