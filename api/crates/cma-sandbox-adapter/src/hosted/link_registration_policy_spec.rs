verus! {

pub open spec fn link_unseen_orders_rule(current: [(u64,u64);2], observed: [(u64,u64);2], matches: bool) -> bool {
    matches <==> current@[0] == observed@[0] && current@[1] == observed@[1]
}

pub open spec fn link_retained_receipt_rule(same_stream: bool, held_fence: u64, proof_fence: u64, allowed: bool) -> bool {
    allowed <==> same_stream && proof_fence >= held_fence
}

pub open spec fn link_registration_route_rule<Proof, Domain>(current: (u64,u64), observed: (u64,u64), proof: Option<Proof>, domain: Domain, route: RegistrationRoute<Proof,Domain>) -> bool {
    match route {
        RegistrationRoute::Refuse => current != observed,
        RegistrationRoute::Verify(value) => current == observed && proof == Some(value),
        RegistrationRoute::Existing(value) => current == observed && proof is None && value == domain,
    }
}

pub open spec fn next_link_id_rule(prior: u64, next: u64) -> bool {
    next as int == if prior == u64::MAX { 1int } else { prior as int + 1 }
}

pub open spec fn link_registration_cleanup_rule(registered: Option<u64>, finished: u64, matches: bool) -> bool {
    matches <==> registered == Some(finished)
}

}
