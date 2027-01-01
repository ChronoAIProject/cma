//! The exact Sandbox admission write shared by both Account fence callers.

use crate::DOCUMENT_SCHEMA_VERSION;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SubjectFence<'a> {
    pub collection: &'static str,
    pub subject_key: &'static str,
    pub subject: &'a str,
    pub increment_operator: &'static str,
    pub fence_key: &'static str,
    pub increment: i64,
    pub insert_operator: &'static str,
    pub schema_key: &'static str,
    pub schema: i64,
    pub upsert: bool,
}

// Rule — Write exactly the subject's admission fence and initialize the schema only on insert.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subject_admission_fence_result(subject, result)))]
pub fn subject_fence(subject: &str) -> SubjectFence<'_> {
    SubjectFence {
        collection: "sandbox_admissions",
        subject_key: "_id",
        subject,
        increment_operator: "$inc",
        fence_key: "fence",
        increment: 1,
        insert_operator: "$setOnInsert",
        schema_key: "document_schema_version",
        schema: DOCUMENT_SCHEMA_VERSION,
        upsert: true,
    }
}
