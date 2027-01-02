verus! {

pub closed spec fn drain_identity(q: TransactionDrainQualification) -> (Seq<u8>, u64, u64) {
    (q.evidence_digest@, q.maximum_lifetime_seconds, q.finality_bound_seconds)
}

pub closed spec fn drain_execution(q: TransactionDrainQualification) -> Option<[u8; 32]> {
    q.execution_erasure_evidence
}

pub closed spec fn drain_sandbox(q: TransactionDrainQualification) -> Option<[u8; 32]> {
    q.sandbox_claim_evidence
}

pub open spec fn nonzero_drain_digest_rule(digest: Seq<u8>, result: bool) -> bool {
    result <==> exists|i: int| 0 <= i < digest.len() && digest[i] != 0
}

pub open spec fn live_drain_lifetime_rule(seconds: u64, result: bool) -> bool {
    !result <==> seconds == 0 || 3_600 < seconds
}

pub open spec fn drain_limits_rule(
    digest: Seq<u8>, lifetime: u64, finality: u64,
    result: Result<TransactionDrainQualification, DrainQualificationError>,
) -> bool {
    let evidence = nonzero_drain_digest_rule(digest, true);
    let usable_lifetime = 1 <= lifetime <= 3_600;
    let usable_finality = lifetime <= finality <= 86_400;
    match result {
        Err(DrainQualificationError::Required) => !evidence,
        Err(DrainQualificationError::QualifiedLifetime) => evidence && !usable_lifetime,
        Err(DrainQualificationError::QualifiedFinality) => evidence && usable_lifetime && !usable_finality,
        Ok(q) => evidence && usable_lifetime && usable_finality
            && drain_identity(q) == (digest, lifetime, finality)
            && drain_execution(q).is_none() && drain_sandbox(q).is_none(),
        _ => false,
    }
}

pub open spec fn execution_evidence_rule(
    before: TransactionDrainQualification, digest: [u8; 32],
    result: Result<TransactionDrainQualification, DrainQualificationError>,
) -> bool {
    match result {
        Err(DrainQualificationError::ExecutionEvidenceRequired) => nonzero_drain_digest_rule(digest@, false),
        Ok(after) => nonzero_drain_digest_rule(digest@, true)
            && drain_identity(after) == drain_identity(before)
            && drain_sandbox(after) == drain_sandbox(before)
            && drain_execution(after) == Some(digest),
        _ => false,
    }
}

pub open spec fn sandbox_evidence_rule(
    before: TransactionDrainQualification, digest: [u8; 32],
    result: Result<TransactionDrainQualification, DrainQualificationError>,
) -> bool {
    match result {
        Err(DrainQualificationError::SandboxEvidenceRequired) => nonzero_drain_digest_rule(digest@, false),
        Ok(after) => nonzero_drain_digest_rule(digest@, true)
            && drain_identity(after) == drain_identity(before)
            && drain_execution(after) == drain_execution(before)
            && drain_sandbox(after) == Some(digest),
        _ => false,
    }
}

pub open spec fn execution_authority_rule(q: TransactionDrainQualification, result: bool) -> bool {
    result <==> drain_execution(q).is_some()
}

pub open spec fn sandbox_authority_rule(q: TransactionDrainQualification, result: bool) -> bool {
    result <==> drain_sandbox(q).is_some()
}

pub open spec fn drain_seconds_rule(
    qualification: TransactionDrainQualification, observed: Option<u64>, minimum: u64,
    result: Result<u64, DrainQualificationError>,
) -> bool {
    let (_, qualified_lifetime, finality) = drain_identity(qualification);
    let observed_allowed = observed.is_none() || 1 <= observed->Some_0 <= qualified_lifetime;
    match result {
        Err(DrainQualificationError::ObservedLifetime(cap)) => !observed_allowed && cap == qualified_lifetime,
        Err(DrainQualificationError::MinimumDrain) => observed_allowed && 86_400 < minimum,
        Ok(seconds) => observed_allowed && minimum <= 86_400 && seconds >= finality && seconds >= minimum
            && (seconds == minimum || seconds == finality),
        _ => false,
    }
}

pub open spec fn configured_drain_rule(
    qualification: Option<TransactionDrainQualification>, minimum: u64,
    result: Result<TransactionDrainQualification, DrainQualificationError>,
) -> bool {
    match result {
        Err(DrainQualificationError::MinimumDrain) => 86_400 < minimum,
        Err(DrainQualificationError::Required) => minimum <= 86_400 && qualification.is_none(),
        Ok(q) => minimum <= 86_400 && qualification == Some(q),
        _ => false,
    }
}

pub open spec fn drain_lifetime_absence_rule(code: Option<i32>, result: bool) -> bool {
    result <==> code.is_some() && code->Some_0 == 13
}

pub open spec fn worker_drain_bound_rule(
    qualification: TransactionDrainQualification, live: Option<u64>, minimum: u64,
    result: Result<u64, &'static str>,
) -> bool {
    let (_, lifetime, finality) = drain_identity(qualification);
    match live {
        None => result == Err("transaction_lifetime_unobservable"),
        Some(seconds) if seconds == 0 || lifetime < seconds || 86_400 < minimum =>
            result == Err("transaction_lifetime_exceeds_qualification"),
        Some(_) => result == Ok(if finality < minimum { minimum } else { finality }),
    }
}

pub open spec fn optional_authority_valid(evidence: OptionalDrainEvidence) -> bool {
    match evidence {
        OptionalDrainEvidence::Absent => true,
        OptionalDrainEvidence::Malformed => false,
        OptionalDrainEvidence::Decoded(bytes) => nonzero_drain_digest_rule(bytes@, true),
    }
}

pub open spec fn optional_authority_matches(evidence: OptionalDrainEvidence, stored: Option<[u8; 32]>) -> bool {
    match evidence {
        OptionalDrainEvidence::Absent => stored.is_none(),
        OptionalDrainEvidence::Malformed => false,
        OptionalDrainEvidence::Decoded(bytes) => stored == Some(bytes),
    }
}

pub open spec fn drain_record_rule(
    evidence: &DrainRecordEvidence, deployment: &str, database: &str, cohort: &str,
    result: Result<TransactionDrainQualification, DrainQualificationError>,
) -> bool {
    let identity_ok = evidence.deployment@ == deployment@ && evidence.database@ == database@ && evidence.cohort@ == cohort@;
    let usable_identity = identity_ok && evidence.lifetime >= 0 && evidence.finality >= 0
        && evidence.digest.is_some() && nonzero_drain_digest_rule(evidence.digest->Some_0@, true);
    let usable_lifetime = 1 <= evidence.lifetime <= 3_600;
    let usable_finality = evidence.lifetime <= evidence.finality <= 86_400;
    let qualified = usable_identity && usable_lifetime && usable_finality;
    let exec_ok = optional_authority_valid(evidence.execution);
    let sandbox_ok = optional_authority_valid(evidence.sandbox);
    match result {
        Err(DrainQualificationError::Required) => !usable_identity,
        Err(DrainQualificationError::QualifiedLifetime) => usable_identity && !usable_lifetime,
        Err(DrainQualificationError::QualifiedFinality) => usable_identity && usable_lifetime && !usable_finality,
        Err(DrainQualificationError::ExecutionEvidenceRequired) => qualified && !exec_ok,
        Err(DrainQualificationError::SandboxEvidenceRequired) => qualified && exec_ok && !sandbox_ok,
        Ok(q) => qualified && exec_ok && sandbox_ok
            && drain_identity(q) == (evidence.digest->Some_0@, evidence.lifetime as u64, evidence.finality as u64)
            && optional_authority_matches(evidence.execution, drain_execution(q))
            && optional_authority_matches(evidence.sandbox, drain_sandbox(q)),
        _ => false,
    }
}

pub open spec fn optional_drain_evidence_rule(present: bool, digest: Option<[u8; 32]>, result: OptionalDrainEvidence) -> bool {
    match result {
        OptionalDrainEvidence::Absent => !present,
        OptionalDrainEvidence::Malformed => present && digest.is_none(),
        OptionalDrainEvidence::Decoded(bytes) => present && digest == Some(bytes),
    }
}

pub open spec fn drain_refusal_rule(error: DrainQualificationError, result: DrainRefusal) -> bool {
    match result {
        DrainRefusal::QualificationRequired => error is Required,
        DrainRefusal::ExecutionEvidenceRequired => error is ExecutionEvidenceRequired,
        DrainRefusal::SandboxEvidenceRequired => error is SandboxEvidenceRequired,
        DrainRefusal::Invalid { parameter, maximum_seconds } =>
            (error is QualifiedLifetime && parameter@ == "qualified transaction lifetime"@ && maximum_seconds == 3600)
            || (error is QualifiedFinality && parameter@ == "qualified transaction finality"@ && maximum_seconds == 86_400)
            || (match error {
                DrainQualificationError::ObservedLifetime(cap) =>
                    parameter@ == "transactionLifetimeLimitSeconds"@ && maximum_seconds == cap,
                _ => false,
            })
            || (error is MinimumDrain && parameter@ == "CHRONO_ACCOUNT_ERASURE_TRANSACTION_DRAIN_SECONDS"@
                && maximum_seconds == 86_400),
    }
}

pub open spec fn drain_hex_value(byte: u8) -> Option<u8> {
    if 48 <= byte <= 57 {
        Some((byte - 48) as u8)
    } else if 97 <= byte <= 102 {
        Some((byte - 87) as u8)
    } else {
        None
    }
}

pub open spec fn drain_hex_digit_rule(byte: u8, result: Option<u8>) -> bool {
    result == drain_hex_value(byte)
}

pub open spec fn drain_hex_pair(hex: Seq<u8>, index: int, decoded: u8) -> bool {
    let high = drain_hex_value(hex[2 * index]);
    let low = drain_hex_value(hex[2 * index + 1]);
    high.is_some() && low.is_some() && decoded == 16 * high->Some_0 + low->Some_0
}

pub open spec fn drain_hex_decode_rule(hex: Seq<u8>, result: Option<[u8; 32]>) -> bool {
    match result {
        None => hex.len() != 64 || exists|i: int| 0 <= i < hex.len() && #[trigger] drain_hex_value(hex[i]).is_none(),
        Some(decoded) => hex.len() == 64 && forall|i: int| 0 <= i < 32 ==> drain_hex_pair(hex, i, decoded@[i]),
    }
}

}
