//! Transaction drain qualification and admission for destructive account effects.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("drain_qualification_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_LIFETIME_SECONDS: u64 = 3_600;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_DRAIN_SECONDS: u64 = 86_400;

/// An absent qualification or a limit that cannot authorize this drain.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrainQualificationError {
    Required,
    ExecutionEvidenceRequired,
    SandboxEvidenceRequired,
    QualifiedLifetime,
    QualifiedFinality,
    ObservedLifetime(u64),
    MinimumDrain,
}

/// The existing cohort refusal and any limit shown to the operator.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DrainRefusal {
    QualificationRequired,
    ExecutionEvidenceRequired,
    SandboxEvidenceRequired,
    Invalid {
        parameter: &'static str,
        maximum_seconds: u64,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl DrainQualificationError {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_refusal_rule(self, result)))]
    pub fn refusal(self) -> DrainRefusal {
        match self {
            Self::Required => DrainRefusal::QualificationRequired,
            Self::ExecutionEvidenceRequired => DrainRefusal::ExecutionEvidenceRequired,
            Self::SandboxEvidenceRequired => DrainRefusal::SandboxEvidenceRequired,
            Self::QualifiedLifetime => DrainRefusal::Invalid {
                parameter: "qualified transaction lifetime",
                maximum_seconds: MAX_LIFETIME_SECONDS,
            },
            Self::QualifiedFinality => DrainRefusal::Invalid {
                parameter: "qualified transaction finality",
                maximum_seconds: MAX_DRAIN_SECONDS,
            },
            Self::ObservedLifetime(maximum_seconds) => DrainRefusal::Invalid {
                parameter: "transactionLifetimeLimitSeconds",
                maximum_seconds,
            },
            Self::MinimumDrain => DrainRefusal::Invalid {
                parameter: "CHRONO_ACCOUNT_ERASURE_TRANSACTION_DRAIN_SECONDS",
                maximum_seconds: MAX_DRAIN_SECONDS,
            },
        }
    }
}

/// An optional, decoded digest observation from the qualification record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum OptionalDrainEvidence {
    Absent,
    Malformed,
    Decoded([u8; 32]),
}

/// Decoded qualification facts read for one deployment, database and writer cohort.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DrainRecordEvidence<'a> {
    pub deployment: &'a str,
    pub database: &'a str,
    pub cohort: &'a str,
    pub digest: Option<[u8; 32]>,
    pub lifetime: i64,
    pub finality: i64,
    pub execution: OptionalDrainEvidence,
    pub sandbox: OptionalDrainEvidence,
}

/// Limits from an independently verified writer and transaction qualification.
///
/// The caller must bind the evidence to this database and every writer, prove
/// that new references observe the erasure barrier, and maintain the qualified
/// limits throughout cleanup. The finality bound includes transaction cleanup,
/// acknowledgement and clock uncertainty; a server TTL alone is insufficient.
/// Configuration and a readable Mongo parameter cannot mint this authority.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransactionDrainQualification {
    evidence_digest: [u8; 32],
    maximum_lifetime_seconds: u64,
    finality_bound_seconds: u64,
    execution_erasure_evidence: Option<[u8; 32]>,
    sandbox_claim_evidence: Option<[u8; 32]>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl TransactionDrainQualification {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_limits_rule(evidence_digest@, maximum_lifetime_seconds, finality_bound_seconds, result)))]
    pub fn from_verified_limits(
        evidence_digest: [u8; 32],
        maximum_lifetime_seconds: u64,
        finality_bound_seconds: u64,
    ) -> Result<Self, DrainQualificationError> {
        if !has_drain_evidence(&evidence_digest) {
            return Err(DrainQualificationError::Required);
        }
        if !live_lifetime_admitted(maximum_lifetime_seconds) {
            return Err(DrainQualificationError::QualifiedLifetime);
        }
        if finality_bound_seconds < maximum_lifetime_seconds
            || finality_bound_seconds > MAX_DRAIN_SECONDS
        {
            return Err(DrainQualificationError::QualifiedFinality);
        }
        Ok(Self {
            evidence_digest,
            maximum_lifetime_seconds,
            finality_bound_seconds,
            execution_erasure_evidence: None,
            sandbox_claim_evidence: None,
        })
    }

    /// Bind an independent receipt confirming compatible serving and rollback
    /// readers, drained incompatible writers, and a reconciled legacy cohort.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures execution_evidence_rule(self, evidence_digest, result)))]
    pub fn with_execution_erasure(
        self,
        evidence_digest: [u8; 32],
    ) -> Result<Self, DrainQualificationError> {
        if !has_drain_evidence(&evidence_digest) {
            return Err(DrainQualificationError::ExecutionEvidenceRequired);
        }
        let mut qualified = self;
        qualified.execution_erasure_evidence = Some(evidence_digest);
        Ok(qualified)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures execution_authority_rule(self, result)))]
    pub fn allows_execution_erasure(self) -> bool {
        self.execution_erasure_evidence.is_some()
    }

    /// Qualify the actual erasure writers, including rollback consumers, for
    /// this database. Older workers must be fenced or stopped and all of their
    /// admitted pages settled. Reconcile previously erased hierarchies before
    /// admitting late holds that assert intact custody.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_evidence_rule(self, evidence_digest, result)))]
    pub fn with_sandbox_claims(
        self,
        evidence_digest: [u8; 32],
    ) -> Result<Self, DrainQualificationError> {
        if !has_drain_evidence(&evidence_digest) {
            return Err(DrainQualificationError::SandboxEvidenceRequired);
        }
        let mut qualified = self;
        qualified.sandbox_claim_evidence = Some(evidence_digest);
        Ok(qualified)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_authority_rule(self, result)))]
    pub fn allows_sandbox_claims(self) -> bool {
        self.sandbox_claim_evidence.is_some()
    }

    /// Bound the drain using the qualified finality and deployment minimum.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_seconds_rule(self, observed_lifetime, minimum, result)))]
    pub fn seconds(
        self,
        observed_lifetime: Option<u64>,
        minimum: u64,
    ) -> Result<u64, DrainQualificationError> {
        if matches!(observed_lifetime, Some(seconds) if seconds == 0 || seconds > self.maximum_lifetime_seconds)
        {
            return Err(DrainQualificationError::ObservedLifetime(
                self.maximum_lifetime_seconds,
            ));
        }
        if minimum > MAX_DRAIN_SECONDS {
            return Err(DrainQualificationError::MinimumDrain);
        }
        Ok(if self.finality_bound_seconds > minimum {
            self.finality_bound_seconds
        } else {
            minimum
        })
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nonzero_drain_digest_rule(digest@, result)))]
pub fn has_drain_evidence(digest: &[u8; 32]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 32, forall|i: int| 0 <= i < index ==> digest@[i] == 0,
        decreases 32 - index
    ))]
    while index < digest.len() {
        if digest[index] != 0 {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_drain_lifetime_rule(seconds, result)))]
pub fn live_lifetime_admitted(seconds: u64) -> bool {
    seconds > 0 && seconds <= MAX_LIFETIME_SECONDS
}

/// Check the configured minimum before consulting the qualification.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures configured_drain_rule(qualification, minimum, result)))]
pub fn admit_configured_drain(
    qualification: Option<TransactionDrainQualification>,
    minimum: u64,
) -> Result<TransactionDrainQualification, DrainQualificationError> {
    if minimum > MAX_DRAIN_SECONDS {
        return Err(DrainQualificationError::MinimumDrain);
    }
    match qualification {
        Some(qualification) => Ok(qualification),
        None => Err(DrainQualificationError::Required),
    }
}

/// A denied administrative read may use the independently qualified lifetime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_lifetime_absence_rule(command_code, result)))]
pub fn allow_unobserved_lifetime(command_code: Option<i32>) -> bool {
    command_code == Some(13)
}

/// A worker must freshly observe a valid lifetime before opening a record page.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_drain_bound_rule(qualification, live, minimum, result)))]
pub fn worker_drain_bound(
    qualification: TransactionDrainQualification,
    live: Option<u64>,
    minimum: u64,
) -> Result<u64, &'static str> {
    let Some(live) = live else {
        return Err("transaction_lifetime_unobservable");
    };
    match qualification.seconds(Some(live), minimum) {
        Ok(seconds) => Ok(seconds),
        Err(_) => Err("transaction_lifetime_exceeds_qualification"),
    }
}

/// Bind the decoded record to this writer cohort and attach each authority in order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_record_rule(&evidence, deployment, database, cohort, result)))]
pub fn qualify_drain_record(
    evidence: DrainRecordEvidence<'_>,
    deployment: &str,
    database: &str,
    cohort: &str,
) -> Result<TransactionDrainQualification, DrainQualificationError> {
    if evidence.deployment != deployment
        || evidence.database != database
        || evidence.cohort != cohort
        || evidence.lifetime < 0
        || evidence.finality < 0
    {
        return Err(DrainQualificationError::Required);
    }
    let Some(digest) = evidence.digest else {
        return Err(DrainQualificationError::Required);
    };
    let mut qualification = TransactionDrainQualification::from_verified_limits(
        digest,
        evidence.lifetime as u64,
        evidence.finality as u64,
    )?;
    match evidence.execution {
        OptionalDrainEvidence::Absent => {}
        OptionalDrainEvidence::Malformed => {
            return Err(DrainQualificationError::ExecutionEvidenceRequired)
        }
        OptionalDrainEvidence::Decoded(digest) => {
            qualification = qualification.with_execution_erasure(digest)?;
        }
    }
    match evidence.sandbox {
        OptionalDrainEvidence::Absent => {}
        OptionalDrainEvidence::Malformed => {
            return Err(DrainQualificationError::SandboxEvidenceRequired)
        }
        OptionalDrainEvidence::Decoded(digest) => {
            qualification = qualification.with_sandbox_claims(digest)?;
        }
    }
    Ok(qualification)
}

/// Preserve the difference between absent, malformed, and decoded optional evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures optional_drain_evidence_rule(present, digest, result)))]
pub fn observe_optional_drain_evidence(
    present: bool,
    digest: Option<[u8; 32]>,
) -> OptionalDrainEvidence {
    if !present {
        OptionalDrainEvidence::Absent
    } else {
        match digest {
            Some(digest) => OptionalDrainEvidence::Decoded(digest),
            None => OptionalDrainEvidence::Malformed,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_hex_digit_rule(byte, result)))]
pub fn drain_hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

/// Decode the exact 64 lowercase hexadecimal bytes of stored drain evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_hex_decode_rule(hex@, result)))]
pub fn decode_drain_hex(hex: &[u8]) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut decoded = [0; 32];
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant hex.len() == 64, index <= 32,
            forall|i: int| 0 <= i < index ==> drain_hex_pair(hex@, i, decoded@[i]),
        decreases 32 - index,
    ))]
    while index < 32 {
        let offset = index * 2;
        let high = drain_hex_digit(hex[offset])?;
        let low = drain_hex_digit(hex[offset + 1])?;
        decoded[index] = high * 16 + low;
        index += 1;
    }
    Some(decoded)
}

#[cfg(test)]
impl TransactionDrainQualification {
    pub(super) fn fixture() -> Self {
        Self::from_verified_limits([1; 32], 60, 120).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_digest_input_preserves_qualification_debug_fields() {
        let authority = TransactionDrainQualification::fixture()
            .with_execution_erasure([2; 32])
            .unwrap();
        assert_eq!(
            format!("{authority:?}"),
            concat!(
                "TransactionDrainQualification { ",
                "evidence_digest: [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, ",
                "1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1], ",
                "maximum_lifetime_seconds: 60, finality_bound_seconds: 120, ",
                "execution_erasure_evidence: Some([2, 2, 2, 2, 2, 2, 2, 2, ",
                "2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2]), ",
                "sandbox_claim_evidence: None }",
            ),
        );
    }

    #[test]
    fn qualification_refuses_evidence_lifetime_and_finality_in_order() {
        assert!(matches!(
            TransactionDrainQualification::from_verified_limits([0; 32], 0, 86_401),
            Err(DrainQualificationError::Required)
        ));
        assert!(matches!(
            TransactionDrainQualification::from_verified_limits([1; 32], 0, 86_401),
            Err(DrainQualificationError::QualifiedLifetime)
        ));
        assert!(matches!(
            TransactionDrainQualification::from_verified_limits([1; 32], 60, 59),
            Err(DrainQualificationError::QualifiedFinality)
        ));
        let authority =
            TransactionDrainQualification::from_verified_limits([1; 32], 3600, 86_400).unwrap();
        assert_eq!(authority.seconds(Some(3600), 86_400).unwrap(), 86_400);
        assert!(matches!(
            authority.seconds(Some(3601), 86_401),
            Err(DrainQualificationError::ObservedLifetime(3600))
        ));
        assert!(matches!(
            authority.seconds(None, 86_401),
            Err(DrainQualificationError::MinimumDrain)
        ));
    }

    #[test]
    fn explicit_qualification_is_required_even_for_a_readable_lifetime() {
        assert!(TransactionDrainQualification::from_verified_limits([0; 32], 60, 120).is_err());
        assert!(TransactionDrainQualification::from_verified_limits([1; 32], 0, 120).is_err());
        assert!(TransactionDrainQualification::from_verified_limits([1; 32], 60, 59).is_err());
        assert!(TransactionDrainQualification::from_verified_limits([1; 32], 3601, 86400).is_err());
        assert!(TransactionDrainQualification::from_verified_limits([1; 32], 60, 86401).is_err());
    }

    #[test]
    fn execution_erasure_requires_separate_evidence() {
        let authority = TransactionDrainQualification::fixture();
        assert!(!authority.allows_execution_erasure());
        assert!(authority.with_execution_erasure([0; 32]).is_err());
        assert!(authority
            .with_execution_erasure([2; 32])
            .unwrap()
            .allows_execution_erasure());
    }

    #[test]
    fn observed_lifetime_cannot_exceed_the_qualified_writer_bound() {
        let authority = TransactionDrainQualification::fixture();
        assert_eq!(authority.seconds(Some(60), 0).unwrap(), 120);
        assert_eq!(authority.seconds(None, 0).unwrap(), 120);
        assert_eq!(authority.seconds(Some(60), 240).unwrap(), 240);
        assert!(authority.seconds(Some(61), 120).is_err());
        assert!(authority.seconds(Some(0), 120).is_err());
        assert!(authority.seconds(None, u64::MAX).is_err());
    }
}
