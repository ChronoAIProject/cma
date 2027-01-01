//! Resumable read-model jobs. Progress never changes the allocation ledger.
use super::{decode, encode, unavailable, CONTROL};
use crate::pool::DB_DEADLINE;
use crate::report_progress_rules::{binding_timestamp, progress_read, progress_write};
use crate::sandbox_metrics::Result;
use crate::{control_fence, metric_bindings, ReportingStore};
use mongodb::bson::doc;
use serde::{Deserialize, Serialize};
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Progress {
    pub after: Option<String>,
    pub from: u64,
    pub to: u64,
}
impl ReportingStore {
    // formal: blocked — MongoDB BSON lookup and decoding supply the retained record to report_progress_rules::progress_read. | report_progress_rules::progress_read
    pub async fn progress(&self, key: &str) -> Result<Progress> {
        let record = self
            .collection(CONTROL)
            .find_one(doc! {"_id":key})
            .await
            .map_err(unavailable)?
            .filter(|d| d.contains_key("record"))
            .map(|d| decode(&d));
        progress_read(record, Progress::default())
    }
    // formal: blocked — MongoDB update result supplies the match count to report_progress_rules::progress_write. | report_progress_rules::progress_write
    pub async fn save_progress(&self, key: &str, holder: &str, value: &Progress) -> Result<()> {
        let changed = self
            .collection(CONTROL)
            .update_one(
                control_fence(key, holder),
                doc! {"$set":{"record":encode(value)?}},
            )
            .await
            .map_err(unavailable)?
            .matched_count;
        progress_write(changed)
    }
    // formal: blocked — MongoDB BSON read supplies the signed timestamp to report_progress_rules::binding_timestamp. | report_progress_rules::binding_timestamp
    pub async fn first_binding_at(&self) -> Result<Option<u64>> {
        self.collection(metric_bindings::COLLECTION)
            .find_one(doc! {})
            .sort(doc! {"valid_from":1})
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?
            .map(|d| {
                d.get_i64("valid_from")
                    .map(binding_timestamp)
                    .map_err(unavailable)
            })
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_keeps_the_retained_bson_shape() {
        let progress = Progress {
            after: Some("last".into()),
            from: 100,
            to: 200,
        };
        let record = doc! {"after":"last","from":100_i64,"to":200_i64};
        assert_eq!(encode(&progress).unwrap(), record.clone().into());

        let stored = doc! {"document_schema_version":1_i64,"record":record};
        let decoded: Progress = decode(&stored).unwrap();
        assert_eq!(decoded.after.as_deref(), Some("last"));
        assert_eq!((decoded.from, decoded.to), (100, 200));
        assert_eq!(
            encode(&Progress::default()).unwrap(),
            doc! {"after":mongodb::bson::Bson::Null,"from":0_i64,"to":0_i64}.into()
        );
    }
}
