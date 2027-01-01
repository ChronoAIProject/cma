use cma_sandbox_adapter::hosted_attachment_order_policy::*;
use vstd::prelude::*;

verus! {

pub fn domain_other() {
    let agent = AttachmentDomain::Sandbox.other();
    let sandbox = AttachmentDomain::Agent.other();
    assert(agent == AttachmentDomain::Agent && sandbox == AttachmentDomain::Sandbox); // checks other_attachment_domain_rule with attachment_order_policy::domain_other in attachment_order::issuance_and_receipt_fences
}

pub fn issue_route() {
    let stale = attachment_issuance(3, 4, false, 8, 128);
    let forgotten = attachment_issuance(8, 4, false, 8, 127);
    let full = attachment_issuance(9, 4, false, 8, 128);
    assert(stale == IssuanceRoute::Allow && forgotten == IssuanceRoute::Refuse && full == IssuanceRoute::ObserveEviction); // checks attachment_issuance_rule with attachment_order_policy::issue_route in attachment_order::issuance_and_receipt_fences
}

pub fn eligible_row() {
    let valid = EvictionObservation { domain: AttachmentDomain::Agent, origin: 2, sequence: 3, accepted: None, pending: false, latest: (1, 2), active: 0, invalidates_link: false };
    let active = EvictionObservation { active: 1, ..valid };
    let accepted = EvictionObservation { accepted: Some((2,3)), ..valid };
    let first = attachment_eviction_eligible(valid, AttachmentDomain::Agent, 9);
    let second = attachment_eviction_eligible(active, AttachmentDomain::Agent, 9);
    let third = attachment_eviction_eligible(accepted, AttachmentDomain::Agent, 9);
    assert(first && !second && !third); // checks attachment_eviction_eligible_rule with attachment_order_policy::eligible_row in attachment_order::eviction_uses_complete_history_and_first_minimum
}

pub fn lexicographic_order() {
    let origin = attachment_order_before((2,9),(3,1));
    let sequence = attachment_order_before((2,9),(2,10));
    let equal = attachment_order_before((2,9),(2,9));
    assert(origin && sequence && !equal); // checks attachment_order_before_rule with attachment_order_policy::lexicographic_order in attachment_order::issuance_and_receipt_fences
}

pub fn eviction_priority() {
    let same = EvictionObservation { domain: AttachmentDomain::Agent, origin: 9, sequence: 3, accepted: None, pending: false, latest: (1,2), active: 0, invalidates_link: false };
    let other = EvictionObservation { domain: AttachmentDomain::Sandbox, origin: 1, ..same };
    let preferred = attachment_eviction_before(same, other, AttachmentDomain::Agent);
    let reverse = attachment_eviction_before(other, same, AttachmentDomain::Agent);
    assert(preferred && !reverse); // checks attachment_eviction_before_rule with attachment_order_policy::eviction_priority in attachment_order::eviction_uses_complete_history_and_first_minimum
}

pub fn full_eviction_scan() {
    let old = EvictionObservation { domain: AttachmentDomain::Agent, origin: 3, sequence: 5, accepted: None, pending: false, latest: (1,2), active: 0, invalidates_link: false };
    let first = EvictionObservation { origin: 2, active: 1, ..old };
    let best = EvictionObservation { origin: 2, ..old };
    let found = attachment_eviction_candidate(&[first, old, best, best], AttachmentDomain::Agent, 9);
    proof { reveal_with_fuel(eviction_choice, 6); }
    assert(found == Some(2)); // checks attachment_eviction_candidate_rule with attachment_order_policy::full_eviction_scan in attachment_order::eviction_uses_complete_history_and_first_minimum
}

pub fn advances_only() {
    let good = attachment_order_advances((3,1),(2,9),7,7);
    let old_fence = attachment_order_advances((3,1),(2,9),6,7);
    let same_order = attachment_order_advances((2,9),(2,9),8,7);
    assert(good && !old_fence && !same_order); // checks attachment_order_advances_rule with attachment_order_policy::advances_only in attachment_order::issuance_and_receipt_fences
}

pub fn renewed_fence() {
    let raised = attachment_renewal(9,7);
    let old = attachment_renewal(6,7);
    assert(raised == (true,9) && old == (false,7)); // checks attachment_renewal_rule with attachment_order_policy::renewed_fence in attachment_order::issuance_and_receipt_fences
}

pub fn complete_settlement() {
    proof { reveal_strlit("boot"); reveal_strlit("operation"); reveal_strlit("other"); }
    let original = SettledObservation { boot: "boot", operation: "operation", origin: 4, sequence: 9, latest: (4,9) };
    let future = SettledObservation { latest: (4,8), ..original };
    let wrong = SettledObservation { operation: "other", ..original };
    let found = attachment_is_settled(&[future, wrong, original], "boot", "operation");
    let refused = attachment_is_settled(&[future, wrong], "boot", "operation");
    assert(found && !refused); // checks attachment_settled_rule with attachment_order_policy::complete_settlement in attachment_order::issuance_and_receipt_fences
}

pub fn open_domain() {
    let both = attachment_open_domain(true,true);
    let agent = attachment_open_domain(false,true);
    let absent = attachment_open_domain(false,false);
    assert(both == Some(AttachmentDomain::Sandbox) && agent == Some(AttachmentDomain::Agent) && absent is None); // checks attachment_open_domain_rule with attachment_order_policy::open_domain in attachment_order::issuance_and_receipt_fences
}

pub fn proof_required() {
    let old = attachment_proof_needed(Some(AttachmentDomain::Agent), AttachmentDomain::Sandbox, false, None);
    let cached = attachment_proof_needed(None, AttachmentDomain::Sandbox, true, None);
    let no_link_authority = attachment_proof_needed(Some(AttachmentDomain::Sandbox), AttachmentDomain::Sandbox, false, Some(None));
    let exact = attachment_proof_needed(Some(AttachmentDomain::Sandbox), AttachmentDomain::Sandbox, true, Some(Some(AttachmentDomain::Sandbox)));
    assert(old && cached && no_link_authority && !exact); // checks attachment_proof_needed_rule with attachment_order_policy::proof_required in attachment_order::issuance_and_receipt_fences
}

pub fn new_issue_route() {
    let stale = attachment_new_issue(3,4,128);
    let full = attachment_new_issue(4,4,128);
    let under = attachment_new_issue(4,4,127);
    assert(stale == NewIssue::Stale && full == NewIssue::EvictThenInsert && under == NewIssue::Insert); // checks attachment_new_issue_rule with attachment_order_policy::new_issue_route in attachment_order::issuance_and_receipt_fences
}

pub fn forgotten_scope() {
    let agent = attachment_forgotten(7,0);
    let sandbox = attachment_forgotten(0,7);
    let neither = attachment_forgotten(0,0);
    assert(agent && sandbox && !neither); // checks attachment_forgotten_rule with attachment_order_policy::forgotten_scope in attachment_order::issuance_and_receipt_fences
}

pub fn exact_confirmation() {
    let equal = attachment_confirmation_allowed(7,7);
    let older = attachment_confirmation_allowed(7,6);
    assert(equal && !older); // checks attachment_confirmation_rule with attachment_order_policy::exact_confirmation in attachment_order::issuance_and_receipt_fences
}

pub fn invalidation_observed() {
    let observed = attachment_invalidation_cleared(Some(7));
    let absent = attachment_invalidation_cleared(None);
    assert(observed && !absent); // checks attachment_invalidation_rule with attachment_order_policy::invalidation_observed in attachment_order::issuance_and_receipt_fences
}

}
