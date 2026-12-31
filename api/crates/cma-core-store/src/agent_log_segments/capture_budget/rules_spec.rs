use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn capture_sizing_start_rule<Proof>(
    active_count: i64, proof: Option<Proof>, result: SizingStart<Proof>,
) -> bool {
    match result {
        SizingStart::Conflict => active_count == 0,
        SizingStart::ReadProof(selected) => active_count != 0 && proof == Some(selected),
        SizingStart::Uncertified => active_count != 0 && proof is None,
    }
}

pub open spec fn capture_sizing_read_rule(
    proof_bytes: Option<i64>, active_bytes: i64, remaining: i64, result: SizingRead,
) -> bool {
    let measured = match proof_bytes {
        Some(bytes) => bytes,
        None => active_bytes,
    };
    match result {
        SizingRead::OverBudget(bytes) => remaining < measured && bytes == measured,
        SizingRead::Latest => measured <= remaining && proof_bytes is Some,
        SizingRead::Aggregate => measured <= remaining && proof_bytes is None,
    }
}

pub open spec fn capture_certificate_point_rule(
    agent: &str, incarnation: &str, head: i64, revision: i64, point: CertificatePoint<'_>,
) -> bool {
    &&& (point.identity.0@, point.identity.1@) == ("_id"@, agent@)
    &&& (point.incarnation.0@, point.incarnation.1@) == ("head.incarnation"@, incarnation@)
    &&& (point.head_revision.0@, point.head_revision.1) == ("head.revision"@, head)
    &&& (point.agent_revision.0@, point.agent_revision.1) == ("agent_revision"@, revision)
}

}
