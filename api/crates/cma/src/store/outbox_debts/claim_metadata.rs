use super::{integer, string, Bson, Document, WriterError};

pub(super) struct ClaimMetadata {
    pub(super) revision: Option<u64>,
    pub(super) valid: bool,
}

impl ClaimMetadata {
    pub(super) fn read(row: &Document) -> Self {
        let revision = integer(row, "claim_revision")
            .ok()
            .filter(|revision| *revision > 0)
            .map(|revision| revision as u64);
        let valid = match row.get("claim") {
            None => !row.contains_key("claim_revision") || revision.is_some(),
            Some(Bson::Document(claim)) => {
                revision.is_some()
                    && string(claim, "member").is_ok()
                    && integer(claim, "expires_at_ms").is_ok()
                    && matches!(
                        claim.get("invalid_metadata"),
                        None | Some(Bson::Boolean(false))
                    )
            }
            _ => false,
        };
        Self { revision, valid }
    }
}

pub(super) fn stored_attempts(row: &Document) -> Result<u64, WriterError> {
    u64::try_from(integer(row, "attempts")?).map_err(|_| WriterError::Invalid("stored attempts"))
}

pub(super) fn counters_exhausted(attempts: u64, claim_revision: Option<u64>) -> bool {
    attempts == i64::MAX as u64 || claim_revision == Some(i64::MAX as u64)
}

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
