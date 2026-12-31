use super::super::creation_evidence::creation_sandbox_id;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn legacy_source_rule(operation: LegacyOperation, custody: bool, source: LegacySource) -> bool {
    match source {
        LegacySource::Claim => operation is Sandbox && custody,
        LegacySource::NotCovered => operation is Sandbox && !custody,
        LegacySource::Lifecycle => operation is AgentBootstrap,
    }
}

pub open spec fn current_row_rule(stored: Option<i64>, version: i64, current: bool) -> bool {
    current == (stored == Some(version))
}

pub open spec fn lower_hex_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

/// The text is 32 lowercase hexadecimal digits.
pub open spec fn exact_legacy_id(id: &str) -> bool {
    id.spec_bytes().len() == 32 && forall|i: int| 0 <= i < 32 ==> lower_hex_byte(#[trigger] id.spec_bytes()[i])
}

pub open spec fn legacy_id_rule(id: &str, valid: bool) -> bool {
    valid == exact_legacy_id(id)
}

pub open spec fn hex_digit_of(value: int) -> int {
    if value < 10 { 48 + value } else { 87 + value }
}

pub open spec fn hex_digit_rule(value: u8, digit: u8) -> bool {
    digit as int == (if value < 16 { hex_digit_of(value as int) } else { 0 })
}

/// Two digits of the text spell this byte.
pub open spec fn byte_spelled(stored: Seq<u8>, text: Seq<u8>, index: int) -> bool {
    text[2 * index] as int == hex_digit_of(stored[index] as int / 16) && text[2 * index + 1] as int == hex_digit_of(stored[index] as int % 16)
}

pub open spec fn exact_fingerprint(stored: Seq<u8>, digest: &str) -> bool {
    stored.len() == 32 && digest.spec_bytes().len() == 64 && forall|i: int| 0 <= i < 32 ==> #[trigger] byte_spelled(stored, digest.spec_bytes(), i)
}

pub open spec fn fingerprint_matches_rule(stored: &[u8], digest: &str, matches: bool) -> bool {
    matches == exact_fingerprint(stored@, digest)
}

/// The text of a stored claim that is text.
pub open spec fn claim_text<'a>(claim: StoredClaim<'a>) -> &'a str {
    match claim {
        StoredClaim::Text(text) => text,
        _ => arbitrary(),
    }
}

/// The stored claim is the asked one.
pub open spec fn exact_claim(asked: Option<&str>, row: ClaimFacts) -> bool {
    asked matches Some(asked) && row.claim matches StoredClaim::Text(claim) && exact_legacy_id(claim) && claim@ == asked@
}

/// The answer of the first failed check, or none when claim, fingerprint and size are all exact.
pub open spec fn claim_refusal(algorithm: WireAlgorithm, asked: Option<&str>, digest: &str, row: ClaimFacts) -> Option<ClaimAnswer<'static>> {
    if algorithm is Nyxid {
        Some(ClaimAnswer::Gap(LegacyGap::FingerprintUnavailable))
    } else if asked is None || row.claim is Absent {
        Some(ClaimAnswer::Gap(LegacyGap::GenerationAmbiguous))
    } else if row.claim is Other || !exact_legacy_id(claim_text(row.claim)) {
        Some(ClaimAnswer::Unreadable)
    } else if !exact_claim(asked, row) {
        Some(ClaimAnswer::Conflict)
    } else if row.fingerprint is None || row.fingerprint->0@.len() != 32 {
        Some(ClaimAnswer::Unreadable)
    } else if !exact_fingerprint(row.fingerprint->0@, digest) {
        Some(ClaimAnswer::Conflict)
    } else if row.oversize is None {
        Some(ClaimAnswer::Unreadable)
    } else if row.oversize == Some(true) {
        Some(ClaimAnswer::Gap(LegacyGap::RecoveryRequired))
    } else {
        None
    }
}

pub open spec fn claim_answer_rule(algorithm: WireAlgorithm, asked: Option<&str>, digest: &str, row: ClaimFacts, answer: ClaimAnswer) -> bool {
    match claim_refusal(algorithm, asked, digest, row) {
        Some(ClaimAnswer::Gap(gap)) => answer == ClaimAnswer::Gap(gap),
        Some(ClaimAnswer::Conflict) => answer is Conflict,
        Some(_) => answer is Unreadable,
        None => match row.receipt {
            RetainedReceipt::Generic(bytes) if bytes@.len() <= 65_536 => answer == ClaimAnswer::Receipt(claim_text(row.claim), bytes),
            RetainedReceipt::Absent if row.live is Some => if row.live->0 { answer is InProgress } else { answer == ClaimAnswer::Gap(LegacyGap::RecoveryRequired) },
            _ => answer is Unreadable,
        },
    }
}

pub open spec fn receipt_created_rule(status: u16, created: bool) -> bool {
    created == (status == 201)
}

pub open spec fn created_sandbox_exact_rule(id: &str, created_owner: &str, owner: &str, exact: bool) -> bool {
    exact == (creation_sandbox_id(id, true) && created_owner@ == owner@)
}

pub open spec fn lifecycle_identity_rule(stored: &str, asked: Option<&str>, answer: IdentityAnswer) -> bool {
    let named = asked matches Some(asked) ==> asked@ == stored@;
    match answer {
        IdentityAnswer::Unreadable => !exact_legacy_id(stored),
        IdentityAnswer::Conflict => exact_legacy_id(stored) && !named,
        IdentityAnswer::Exact => exact_legacy_id(stored) && named,
    }
}

}
