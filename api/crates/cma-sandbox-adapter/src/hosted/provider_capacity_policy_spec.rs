verus! {

pub open spec fn capacity_proof_status_rule(status: u16, result: ProofStatus) -> bool {
    match result {
        ProofStatus::Success => 200 <= status < 300,
        ProofStatus::Unsupported => status == 404 || status == 501,
        ProofStatus::IdentityConflict => status == 400 || status == 409,
        ProofStatus::Unavailable => !(200 <= status < 300)
            && status != 404 && status != 501 && status != 400 && status != 409,
    }
}

pub open spec fn capacity_proof_declared_body_rule(length: Option<u64>, result: bool) -> bool {
    !result <==> (length matches Some(bytes) && bytes > 262_144)
}

pub open spec fn capacity_proof_chunk_rule(retained: usize, incoming: usize, result: bool) -> bool {
    result <==> (incoming == 0 || retained as int + incoming as int <= 262_144)
}

}
