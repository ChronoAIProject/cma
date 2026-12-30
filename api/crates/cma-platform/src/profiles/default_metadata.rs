//! Publication metadata for deployment-owned default profiles.

use layer2_core::DEFAULT_PROFILE_REVISION;
use mongodb::bson::{Bson, Document};

pub const SEEDED_AT: &str = "2026-09-05T00:00:00Z";

pub fn published_profile(mut document: Document) -> Document {
    document.insert("last_revision", i64::from(DEFAULT_PROFILE_REVISION));
    document.insert("latest_published_at", SEEDED_AT);
    document
}

pub fn default_publication_matches(document: &Document) -> bool {
    document
        .get_i64("last_revision")
        .is_ok_and(|revision| revision == i64::from(DEFAULT_PROFILE_REVISION))
        && document.get("latest_published_at") == Some(&Bson::String(SEEDED_AT.into()))
}

pub fn default_revision_matches(document: &Document, profile_id: &str) -> bool {
    document.get_str("profile_id").ok() == Some(profile_id)
        && document
            .get_i64("revision")
            .is_ok_and(|revision| revision == i64::from(DEFAULT_PROFILE_REVISION))
}

#[cfg(test)]
#[path = "metadata_tests.rs"]
mod tests;
