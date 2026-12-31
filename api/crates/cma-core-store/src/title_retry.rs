//! Optional title retry metadata; old Agent documents remain readable.
use crate::agent_title_state::mutation::rules::title_retry_metadata;
use layer2_core::sandbox::{AgentTitleClaim, AgentTitleStoreError, AGENT_TITLE_MAX_ATTEMPTS};
use mongodb::bson::{doc, Bson, DateTime, Document};

#[derive(Debug, Default)]
pub struct TitleRetry {
    pub attempts: u32,
    pub next_at: Option<DateTime>,
    pub settled: bool,
}
impl TitleRetry {
    // formal: core — Project the original BSON millisecond coordinates through the proved retry eligibility rule. | rules::title_eligible
    pub fn eligible(&self, now: DateTime) -> bool {
        crate::rules::title_eligible(
            self.settled,
            self.next_at.map(|at| at.timestamp_millis()),
            now.timestamp_millis(),
        )
    }
}
// formal: core — Apply the retry limits and defaults to the stored fields. | BSON | Each field is decoded first, and a wrong type refuses the row. | agent_title_state::mutation::rules::title_retry_metadata
pub fn read(document: &Document) -> Result<TitleRetry, AgentTitleStoreError> {
    let record = title_retry_metadata(
        stored_count(document),
        stored_next_attempt(document),
        stored_settled(document),
        AGENT_TITLE_MAX_ATTEMPTS,
    )
    .map_err(|()| AgentTitleStoreError::Corrupt)?;
    Ok(TitleRetry {
        attempts: record.attempts,
        next_at: record.next_at,
        settled: record.settled,
    })
}

// formal: blocked — Decode the attempt count from either integer width. | BSON | A missing or null field has no value. Any other type is refused. | title_mutation::a_retry_row_accepts_only_its_own_stored_types
fn stored_count(document: &Document) -> Result<Option<i64>, ()> {
    match document.get("title_attempt_count") {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::Int32(value)) => Ok(Some(i64::from(*value))),
        Some(Bson::Int64(value)) => Ok(Some(*value)),
        _ => Err(()),
    }
}

// formal: blocked — Decode the next attempt time. | BSON | A missing or null field has no value. Any other type is refused. | title_mutation::a_retry_row_accepts_only_its_own_stored_types
fn stored_next_attempt(document: &Document) -> Result<Option<DateTime>, ()> {
    match document.get("title_next_attempt_at") {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::DateTime(at)) => Ok(Some(*at)),
        _ => Err(()),
    }
}

// formal: blocked — Decode the settled flag. | BSON | A missing or null field has no value. Any other type is refused. | title_mutation::a_retry_row_accepts_only_its_own_stored_types
fn stored_settled(document: &Document) -> Result<Option<bool>, ()> {
    match document.get("title_settled") {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::Boolean(value)) => Ok(Some(*value)),
        _ => Err(()),
    }
}

// formal: blocked — Write the claim's own attempt count and next attempt time as an unsettled retry. | BSON | No choice here. The claim already holds both values. | title_mutation::a_claim_writes_its_count_and_next_time_as_an_open_retry
pub fn claim_fields(claim: &AgentTitleClaim) -> Document {
    doc! { "title_attempt_count": i64::from(claim.attempts()),
    "title_next_attempt_at": DateTime::from_system_time(claim.next_attempt_at()), "title_settled": false }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_metadata_accepts_only_the_original_bson_types() {
        let retry = read(&doc! {
            "title_attempt_count": null,
            "title_next_attempt_at": null,
            "title_settled": null,
        })
        .unwrap();
        assert_eq!(retry.attempts, 0);
        assert_eq!(retry.next_at, None);
        assert!(!retry.settled);

        for rejected in [
            doc! {"title_attempt_count":1.0},
            doc! {"title_next_attempt_at":0_i64},
            doc! {"title_settled":1_i32},
        ] {
            assert!(matches!(
                read(&rejected),
                Err(AgentTitleStoreError::Corrupt)
            ));
        }
    }

    #[test]
    fn old_documents_and_unknown_future_fields_preserve_compatibility() {
        let old = doc! { "title_attempted": true, "title_source": "fallback", "future_field": 7 };
        let retry = read(&old).unwrap();
        assert_eq!(retry.attempts, 0);
        assert!(retry.eligible(DateTime::now()));
        let mut new = old.clone();
        new.extend(doc! { "title_attempt_count": 2_i64, "title_next_attempt_at": DateTime::from_millis(10000), "title_settled": false });
        let retry = read(&new).unwrap();
        assert!(!retry.eligible(DateTime::from_millis(9999)));
        assert!(retry.eligible(DateTime::from_millis(10000)));
        new.insert("title_settled", true);
        assert!(!read(&new).unwrap().eligible(DateTime::from_millis(20000)));
        assert_eq!(
            new.get_str("title_source").unwrap(),
            old.get_str("title_source").unwrap()
        );
        for bad in [-1_i64, 4, i64::MAX] {
            new.insert("title_attempt_count", bad);
            assert!(read(&new).is_err());
        }
    }
}
