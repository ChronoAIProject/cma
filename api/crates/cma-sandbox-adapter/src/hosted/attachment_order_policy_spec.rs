verus! {

pub open spec fn other_attachment_domain_rule(domain: AttachmentDomain, result: AttachmentDomain) -> bool {
    (domain is Agent && result is Sandbox) || (domain is Sandbox && result is Agent)
}

pub open spec fn attachment_issuance_rule(origin: u64, latest: u64, issued: bool, forgotten: u64, length: usize, route: IssuanceRoute) -> bool {
    route == if origin < latest || issued { IssuanceRoute::Allow }
        else if origin <= forgotten { IssuanceRoute::Refuse }
        else if length < 128 { IssuanceRoute::Allow }
        else { IssuanceRoute::ObserveEviction }
}

pub open spec fn same_attachment_domain(left: AttachmentDomain, right: AttachmentDomain) -> bool {
    (left is Agent && right is Agent) || (left is Sandbox && right is Sandbox)
}

pub open spec fn eviction_eligible(row: EvictionObservation, domain: AttachmentDomain, origin: u64) -> bool {
    (!same_attachment_domain(row.domain, domain) || row.origin < origin)
        && row.accepted != Some((row.origin, row.sequence))
        && (!row.pending || row.latest != (row.origin,row.sequence))
        && row.active == 0 && !row.invalidates_link
}

pub open spec fn attachment_eviction_eligible_rule(row: EvictionObservation, domain: AttachmentDomain, origin: u64, result: bool) -> bool {
    result <==> eviction_eligible(row, domain, origin)
}

pub open spec fn order_before(left: (u64,u64), right: (u64,u64)) -> bool {
    left.0 < right.0 || (left.0 == right.0 && left.1 < right.1)
}

pub open spec fn attachment_order_before_rule(left: (u64,u64), right: (u64,u64), result: bool) -> bool {
    result <==> order_before(left,right)
}

pub open spec fn eviction_before(left: EvictionObservation, right: EvictionObservation, domain: AttachmentDomain) -> bool {
    (same_attachment_domain(left.domain, domain) && !same_attachment_domain(right.domain, domain))
        || (same_attachment_domain(left.domain, domain) == same_attachment_domain(right.domain, domain) && order_before((left.origin,left.sequence),(right.origin,right.sequence)))
}

pub open spec fn attachment_eviction_before_rule(left: EvictionObservation, right: EvictionObservation, domain: AttachmentDomain, result: bool) -> bool {
    result <==> eviction_before(left,right,domain)
}

pub open spec fn eviction_choice(rows: Seq<EvictionObservation>, domain: AttachmentDomain, origin: u64, count: int, replace_equal: bool) -> Option<usize>
    recommends 0 <= count <= rows.len(),
    decreases count,
{
    if count <= 0 {
        None
    } else {
        let prior = eviction_choice(rows, domain, origin, count - 1, replace_equal);
        let row = rows[count - 1];
        if eviction_eligible(row, domain, origin) && match prior {
            None => true,
            Some(best) => eviction_before(row, rows[best as int], domain)
                || (replace_equal && !eviction_before(rows[best as int], row, domain)),
        } {
            Some((count - 1) as usize)
        } else {
            prior
        }
    }
}

pub open spec fn attachment_eviction_candidate_rule(rows: Seq<EvictionObservation>, domain: AttachmentDomain, origin: u64, found: Option<usize>) -> bool {
    found == eviction_choice(rows, domain, origin, rows.len() as int, false)
}

pub open spec fn attachment_order_advances_rule(order: (u64,u64), latest: (u64,u64), fence: u64, authority: u64, allowed: bool) -> bool {
    allowed <==> order_before(latest,order) && fence >= authority
}

pub open spec fn attachment_renewal_rule(fence: u64, authority: u64, result: (bool,u64)) -> bool {
    result.0 == (fence > authority) && result.1 == if fence > authority { fence } else { authority }
}

pub open spec fn settled_row(row: SettledObservation<'_>, boot: &str, operation: &str) -> bool {
    row.boot@ == boot@ && row.operation@ == operation@ && !order_before(row.latest, (row.origin,row.sequence))
}

pub open spec fn attachment_settled_rule(rows: Seq<SettledObservation<'_>>, boot: &str, operation: &str, result: bool) -> bool {
    result <==> exists |i: int| 0 <= i < rows.len() && settled_row(#[trigger] rows[i], boot, operation)
}

pub open spec fn attachment_open_domain_rule(sandbox: bool, agent: bool, result: Option<AttachmentDomain>) -> bool {
    result == if sandbox { Some(AttachmentDomain::Sandbox) } else if agent { Some(AttachmentDomain::Agent) } else { None }
}

pub open spec fn attachment_proof_needed_rule(selected: Option<AttachmentDomain>, domain: AttachmentDomain, cached: bool, link: Option<Option<AttachmentDomain>>, result: bool) -> bool {
    let scope_changed = match selected { Some(current) => !same_attachment_domain(current, domain), None => cached };
    let link_changed = match link { Some(Some(current)) => !same_attachment_domain(current, domain), Some(None) => true, None => false };
    result <==> scope_changed || link_changed
}

pub open spec fn attachment_new_issue_rule(origin: u64, latest: u64, length: usize, route: NewIssue) -> bool {
    route == if origin < latest { NewIssue::Stale } else if length == 128 { NewIssue::EvictThenInsert } else { NewIssue::Insert }
}

pub open spec fn attachment_forgotten_rule(agent: u64, sandbox: u64, result: bool) -> bool {
    result <==> agent != 0 || sandbox != 0
}

pub open spec fn attachment_confirmation_rule(pending: u64, proof: u64, allowed: bool) -> bool {
    allowed <==> pending <= proof
}

pub open spec fn attachment_invalidation_rule(invalidated_link: Option<u64>, result: bool) -> bool {
    result <==> invalidated_link is Some
}

}
