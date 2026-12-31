verus! {

pub open spec fn preview_route_rule(method: &str, matched: Option<&str>, eligible: bool) -> bool {
    eligible <==> method@ == "GET"@ && (matched matches Some(path) && path@ == "/api/v1/agents/{id}/files/content"@)
}

pub open spec fn preview_projection_rule<T>(
    method: &str, matched: Option<&str>, enabled: bool, body_len: usize,
    proof: &Option<T>, selected: &Option<T>,
) -> bool {
    if enabled && body_len == 0 && preview_route_rule(method, matched, true) {
        selected == proof
    } else {
        selected is None
    }
}

pub open spec fn preview_size_rule(bytes: usize, accepted: bool) -> bool {
    accepted <==> bytes <= 3072
}

pub open spec fn preview_intake_rule(
    peer_proof: bool, first_bytes: Option<usize>, duplicate: bool,
    method: &str, matched: Option<&str>, action: PreviewIntake,
) -> bool {
    let qualified = first_bytes matches Some(bytes) && bytes <= 3072 && !duplicate
        && preview_route_rule(method, matched, true);
    match action {
        PreviewIntake::Strip => !peer_proof,
        PreviewIntake::Continue => peer_proof && first_bytes is None,
        PreviewIntake::Read => peer_proof && qualified,
        PreviewIntake::Refuse => peer_proof && first_bytes is Some && !qualified,
    }
}

pub open spec fn preview_empty_rule(observed_bytes: Option<usize>, accepted: bool) -> bool {
    accepted <==> observed_bytes == Some(0)
}

pub open spec fn preview_sender_rule(
    sender: &str, member: &str, expires_at_ms: i64, now_ms: i64,
    draining: bool, accepted: bool,
) -> bool {
    accepted <==> sender@ == member@ && now_ms < expires_at_ms && !draining
}

}
