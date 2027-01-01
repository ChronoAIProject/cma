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


pub open spec fn native_recycle_proof_rule<Reply, Proof>(
    reply: Reply, proof: Result<Proof, CapacityRecoveryError>,
    result: Result<(Reply, Proof), CapacityRecoveryError>,
) -> bool {
    match result {
        Ok((connection, confirmation)) => connection == reply && proof == Ok(confirmation),
        Err(error) => proof == Err(error),
    }
}


pub open spec fn capacity_proof_status_result_rule(
    status: ProofStatus, result: Result<(), CapacityRecoveryError>,
) -> bool {
    &&& (result is Ok) == (status is Success)
    &&& (result == Err(CapacityRecoveryError::Unsupported)) == (status is Unsupported)
    &&& (result == Err(CapacityRecoveryError::IdentityConflict)) == (status is IdentityConflict)
    &&& (result == Err(CapacityRecoveryError::Unavailable)) == (status is Unavailable)
}

pub open spec fn native_capacity_transport_rule<Binding>(binding: Option<&Binding>, result: bool) -> bool {
    result <==> binding is Some
}

pub open spec fn required_native_capacity_transport_rule<Transport>(
    transport: Option<Transport>, result: Result<Transport, CapacityRecoveryError>,
) -> bool {
    match transport {
        Some(native) => result == Ok(native),
        None => result == Err(CapacityRecoveryError::Unsupported),
    }
}

}
