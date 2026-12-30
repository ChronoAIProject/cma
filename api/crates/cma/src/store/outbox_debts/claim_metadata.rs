use super::{integer, string, Bson, Document, WriterError};
use cma_sandbox_ops::outbox_debt_rules::{
    outbox_claim_metadata, outbox_claim_revision, ClaimShape,
};

pub(super) struct ClaimMetadata {
    pub(super) revision: Option<u64>,
    pub(super) valid: bool,
}

impl ClaimMetadata {
    pub(super) fn read(row: &Document) -> Self {
        let revision = outbox_claim_revision(integer(row, "claim_revision").ok());
        let (shape, member, expiry, marker) = match row.get("claim") {
            None => (ClaimShape::Missing, false, false, false),
            Some(Bson::Document(claim)) => (
                ClaimShape::Document,
                string(claim, "member").is_ok(),
                integer(claim, "expires_at_ms").is_ok(),
                matches!(
                    claim.get("invalid_metadata"),
                    None | Some(Bson::Boolean(false))
                ),
            ),
            _ => (ClaimShape::Malformed, false, false, false),
        };
        let valid = outbox_claim_metadata(
            shape,
            row.contains_key("claim_revision"),
            revision.is_some(),
            member,
            expiry,
            marker,
        );
        Self { revision, valid }
    }
}

pub(super) fn stored_attempts(row: &Document) -> Result<u64, WriterError> {
    u64::try_from(integer(row, "attempts")?).map_err(|_| WriterError::Invalid("stored attempts"))
}

pub(super) use cma_core_store::outbox_debt_state::counters_exhausted;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_counters_exhaust_at_the_exact_signed_limit() {
        let ceiling = i64::MAX as u64;
        assert!(!counters_exhausted(ceiling - 1, Some(ceiling - 1)));
        assert!(counters_exhausted(ceiling, None));
        assert!(counters_exhausted(0, Some(ceiling)));
        assert!(!counters_exhausted(u64::MAX, Some(u64::MAX)));
    }
}
