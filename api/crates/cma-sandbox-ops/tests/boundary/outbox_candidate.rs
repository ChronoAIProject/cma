use std::cell::RefCell;

use cma_sandbox_ops::{
    credential_material_rules::RetirementVersion,
    outbox_candidate::{read_candidate, StoredCandidatePort, CANDIDATE_EFFECT_FIELDS},
    outbox_candidate_rules::*,
    outbox_claim_metadata::ClaimMetadata,
    outbox_rules::AttemptError,
};
use cma_types::CompensationDebtKind::{self, ChannelUnbind, CredentialRevoke};

#[test]
fn candidate_admission_and_authority_preserve_exact_inputs() {
    let invalid = ClaimMetadata {
        revision: Some(9),
        valid: false,
    };
    let valid = ClaimMetadata {
        valid: true,
        ..invalid
    };
    assert_eq!(
        candidate_origin(invalid, Ok::<_, ()>(Some("origin"))),
        Err(AttemptError::InvalidEnvelope)
    );
    assert_eq!(
        candidate_origin(valid, Err::<Option<&str>, _>("bad identity")),
        Err(AttemptError::InvalidEnvelope)
    );
    assert_eq!(
        candidate_origin(valid, Ok::<_, ()>(Some("origin"))),
        Ok(Some("origin"))
    );
    assert_eq!(
        candidate_payload(Err::<u8, _>("bad payload")),
        Err(AttemptError::InvalidPayload)
    );
    assert_eq!(
        candidate_authority(Ok::<_, ()>(Some(9)), Ok::<_, ()>(Some(12)), None),
        Err(AttemptError::InvalidEnvelope)
    );
    assert_eq!(
        candidate_authority(Ok::<_, ()>(Some(9)), Ok::<_, ()>(Some(12)), Some(true)),
        Ok((Some(9), Some(12), true))
    );
}

#[test]
fn candidate_parked_reads_stored_tags_without_coercion() {
    use CandidateLastError::{Missing, Other, String};
    assert_eq!(candidate_parked(CredentialRevoke, Missing), Some(false));
    assert_eq!(candidate_parked(CredentialRevoke, Other), None);
    assert_eq!(candidate_parked(CredentialRevoke, String("unknown")), None);
    assert_eq!(candidate_parked(ChannelUnbind, Other), Some(false));
    assert_eq!(
        candidate_parked(ChannelUnbind, String("unknown")),
        Some(false)
    );
    for kind in [CredentialRevoke, ChannelUnbind] {
        assert_eq!(
            candidate_parked(kind, String("reauthorization_required")),
            Some(true)
        );
        for tag in [
            "unavailable",
            "authority_mismatch",
            "proof_unavailable",
            "invalid_payload",
            "invalid_envelope",
            "counter_exhausted",
        ] {
            assert_eq!(candidate_parked(kind, String(tag)), Some(false));
        }
    }
    for (tag, expected) in [
        ("reauthorization_required", Some(true)),
        ("unavailable", Some(false)),
        ("authority_mismatch", Some(false)),
        ("proof_unavailable", Some(false)),
        ("invalid_payload", Some(false)),
        ("invalid_envelope", Some(false)),
        ("counter_exhausted", Some(false)),
        ("ReauthorizationRequired", None),
        ("reauthorization_required ", None),
        ("", None),
    ] {
        let previous = mongodb::bson::deserialize_from_bson::<AttemptError>(
            mongodb::bson::Bson::String(tag.into()),
        )
        .ok()
        .map(|error| error == AttemptError::ReauthorizationRequired);
        assert_eq!(previous, expected);
        assert_eq!(candidate_parked(CredentialRevoke, String(tag)), expected);
    }
}

#[test]
fn candidate_shard_and_effect_fields_preserve_the_stored_values() {
    assert_eq!(candidate_shard(-1), None);
    assert_eq!(candidate_shard(0), Some(0));
    assert_eq!(candidate_shard(65_535), Some(65_535));
    assert_eq!(candidate_shard(65_536), None);
    assert_eq!(
        candidate_effect_fields(&[("x", Some(&2)), ("missing", None), ("z", Some(&3))]),
        [("x", &2), ("z", &3)]
    );
    assert_eq!(
        CANDIDATE_EFFECT_FIELDS,
        [
            "debt_key",
            "kind",
            "sandbox_id",
            "owner_id",
            "shard_id",
            "resource_kind",
            "resource_id",
            "op_id",
            "op_fence",
            "payload",
            "guard_resolution",
            "prepared",
            "source_guard",
            "retirement_successor",
            "settlement",
            "attempts",
            "credential_issuance_authority",
            "retirement_credential_supplement"
        ]
    );
}

#[test]
fn candidate_sealed_grant_requires_every_exact_version() {
    let first = RetirementVersion {
        grant: [7; 16],
        scope: [9; 32],
        granted_at_ms: 11,
        token_generation: Some(15),
    };
    assert_eq!(candidate_sealed_grant(&[]), None);
    assert_eq!(candidate_sealed_grant(&[Some(first), None]), None);
    assert_eq!(
        candidate_sealed_grant(&[Some(first), Some(first)]),
        Some(first)
    );
    for mismatch in [
        RetirementVersion {
            grant: [1; 16],
            ..first
        },
        RetirementVersion {
            scope: [1; 32],
            ..first
        },
        RetirementVersion {
            granted_at_ms: 12,
            ..first
        },
        RetirementVersion {
            token_generation: None,
            ..first
        },
    ] {
        assert_eq!(candidate_sealed_grant(&[Some(first), Some(mismatch)]), None);
    }
}

struct CandidateRecorder {
    valid_claim: bool,
    error: CandidateLastError<'static>,
    shard: i64,
    events: RefCell<Vec<&'static str>>,
}

impl StoredCandidatePort for CandidateRecorder {
    type Error = &'static str;
    type Raw = i64;
    type Origin = &'static str;
    type Payload = &'static str;
    type Admission = u8;
    type Authority = u8;
    type Grant = u8;

    fn kind(&self) -> Result<CompensationDebtKind, Self::Error> {
        Ok(CredentialRevoke)
    }
    fn raw(&self, field: &'static str) -> Option<&i64> {
        match field {
            "claim" => Some(&4),
            "op_fence" => Some(&7),
            "payload" => Some(&11),
            _ => None,
        }
    }
    fn claim(&self) -> ClaimMetadata {
        ClaimMetadata {
            revision: Some(9),
            valid: self.valid_claim,
        }
    }
    fn origin(&self) -> Result<Option<Self::Origin>, Self::Error> {
        self.events.borrow_mut().push("origin");
        Ok(Some("original"))
    }
    fn decode_payload(
        &self,
        kind: CompensationDebtKind,
        origin: Option<&&str>,
    ) -> Result<Self::Payload, Self::Error> {
        assert_eq!(kind, CredentialRevoke);
        assert_eq!(origin, Some(&"original"));
        self.events.borrow_mut().push("payload");
        Err("stored payload")
    }
    fn last_error(&self) -> CandidateLastError<'_> {
        self.events.borrow_mut().push("last error");
        self.error
    }
    fn admission(&self) -> Result<Option<u8>, Self::Error> {
        self.events.borrow_mut().push("admission");
        Ok(Some(13))
    }
    fn authority(&self) -> Result<Option<u8>, Self::Error> {
        self.events.borrow_mut().push("authority");
        Ok(Some(17))
    }
    fn debt_key(&self) -> Result<&str, Self::Error> {
        Ok("debt-key")
    }
    fn sandbox_id(&self) -> Result<&str, Self::Error> {
        Ok("sandbox")
    }
    fn owner_id(&self) -> Result<&str, Self::Error> {
        Ok("owner")
    }
    fn sealed_grant(&self, authority: &u8) -> Option<u8> {
        self.events.borrow_mut().push("seal");
        assert_eq!(*authority, 17);
        Some(19)
    }
    fn fence(&self) -> Result<u64, Self::Error> {
        Ok(7)
    }
    fn shard(&self) -> Result<i64, Self::Error> {
        self.events.borrow_mut().push("shard");
        Ok(self.shard)
    }
    fn invalid_shard(&self) -> Self::Error {
        "invalid shard"
    }
    fn attempts(&self) -> Result<u64, Self::Error> {
        self.events.borrow_mut().push("attempts");
        Ok(2)
    }
    fn optional_integer(&self, field: &'static str) -> Result<Option<i64>, Self::Error> {
        self.events.borrow_mut().push(field);
        Ok(Some(if field == "pending_activated_at_ms" {
            4
        } else {
            7
        }))
    }
    fn next_attempt_at_ms(&self) -> Result<i64, Self::Error> {
        self.events.borrow_mut().push("next attempt");
        Ok(22)
    }
}

#[test]
fn candidate_preserves_debt_evidence_and_refusal_order() {
    let port = CandidateRecorder {
        valid_claim: true,
        error: CandidateLastError::String("reauthorization_required"),
        shard: 34,
        events: RefCell::default(),
    };
    let candidate = read_candidate(&port).unwrap();
    assert_eq!(candidate.payload, Err(AttemptError::InvalidPayload));
    assert_eq!(candidate.origin, Some("original"));
    assert_eq!(candidate.effect, [("op_fence", 7), ("payload", 11)]);
    assert_eq!(candidate.stored_fence, Some(7));
    assert_eq!(candidate.stored_claim, Some(4));
    assert_eq!(candidate.stored_claim_revision, None);
    assert_eq!(candidate.claim_revision, Some(9));
    assert!(candidate.reauthorization_parked);
    assert_eq!(candidate.sealed_grant, Some(19));
    assert_eq!(candidate.mint_quiescence_anchor_ms, Some(7));
    assert_eq!(
        *port.events.borrow(),
        [
            "origin",
            "payload",
            "last error",
            "admission",
            "authority",
            "seal",
            "shard",
            "attempts",
            "pending_activated_at_ms",
            "mint_dispatched_at_ms",
            "next attempt"
        ]
    );

    let refused = CandidateRecorder {
        valid_claim: true,
        error: CandidateLastError::Other,
        shard: 34,
        events: RefCell::default(),
    };
    let candidate = read_candidate(&refused).unwrap();
    assert_eq!(candidate.payload, Err(AttemptError::InvalidEnvelope));
    assert_eq!(candidate.origin, Some("original"));
    assert_eq!(candidate.admission, None);
    assert_eq!(candidate.authority, None);
    assert!(!refused.events.borrow().contains(&"seal"));

    let invalid = CandidateRecorder {
        valid_claim: false,
        error: CandidateLastError::Missing,
        shard: -1,
        events: RefCell::default(),
    };
    assert!(matches!(read_candidate(&invalid), Err("invalid shard")));
    assert_eq!(
        &invalid.events.borrow()[..5],
        ["origin", "last error", "admission", "authority", "seal"]
    );
    assert!(!invalid.events.borrow().contains(&"payload"));
    assert!(!invalid.events.borrow().contains(&"attempts"));
}
