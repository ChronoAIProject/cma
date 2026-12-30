//! Publication metadata for deployment-owned default profiles.

use mongodb::bson::Document;

use crate::platform::DEFAULT_PROFILE_REVISION;
use crate::rules::{profile_query_fields_match, ProfileQueryValue};

pub const SEEDED_AT: &str = "2026-09-05T00:00:00Z";

// formal: no decision — Stamp the fixed default publication revision and time into the BSON document.
pub fn published_profile(mut document: Document) -> Document {
    document.insert("last_revision", i64::from(DEFAULT_PROFILE_REVISION));
    document.insert("latest_published_at", SEEDED_AT);
    document
}

// formal: core — Read BSON fields and compare them against the exact default publication metadata. | rules::profile_query_fields_match
pub fn default_publication_matches(document: &Document) -> bool {
    use ProfileQueryValue::{Int64, Text};

    profile_query_fields_match(&[
        (
            document.get_i64("last_revision").ok().map(Int64),
            Int64(i64::from(DEFAULT_PROFILE_REVISION)),
        ),
        (
            document.get_str("latest_published_at").ok().map(Text),
            Text(SEEDED_AT),
        ),
    ])
}

// formal: core — Read BSON fields and compare the immutable revision one row with its expected profile. | rules::profile_query_fields_match
pub fn default_revision_matches(document: &Document, profile_id: &str) -> bool {
    use ProfileQueryValue::{Int64, Text};

    profile_query_fields_match(&[
        (
            document.get_str("profile_id").ok().map(Text),
            Text(profile_id),
        ),
        (
            document.get_i64("revision").ok().map(Int64),
            Int64(i64::from(DEFAULT_PROFILE_REVISION)),
        ),
    ])
}
