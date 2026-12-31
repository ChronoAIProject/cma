use mongodb::bson::{Binary, DateTime};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct OperationIdDoc {
    pub(super) subject: String,
    pub(super) operation: String,
    pub(super) key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct OperationDoc {
    #[serde(rename = "_id")]
    pub(super) id: OperationIdDoc,
    pub(super) document_schema_version: i64,
    #[serde(default)]
    pub(super) claim_id: Option<String>,
    pub(super) fingerprint: Binary,
    pub(super) outcome: Option<Binary>,
    #[serde(default)]
    pub(super) lease_expires_at: Option<DateTime>,
    #[serde(default)]
    pub(super) recovery_required: bool,
    #[serde(default)]
    pub(super) expires_at: Option<DateTime>,
}
