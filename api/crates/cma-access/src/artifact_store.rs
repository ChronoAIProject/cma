//! Indexed reads and publication capacity for the Agent artifact registry.

use bson::{doc, Document};

use crate::rules::artifact_page_bounds;
pub use crate::rules::{artifact_publication_room, MAX_AGENT_ARTIFACTS};

pub struct ArtifactPageQuery {
    pub filter: Document,
    pub projection: Document,
    pub sort: Document,
    pub limit: i64,
}

/// Return the stored index and metadata fields used by both metadata reads.
// formal: blocked — Encode the metadata-only projection. | bson::doc! | Encode fixed keys without selecting from caller data. | artifact_store::artifact_pages_preserve_metadata_and_lookahead
pub fn artifact_metadata_projection() -> Document {
    doc! {
        "_id":1, "agent_id":1, "binding":1, "document_schema_version":1,
        "record.metadata":1, "record.binding":1, "record.authorization":1,
    }
}

/// Plan a page under the caller's validated Agent and binding filter.
// formal: blocked — Encode the exclusive cursor and metadata-only page. | bson::Document and bson::doc! | artifact_page_bounds proves the cursor and lookahead. | artifact_store::artifact_pages_preserve_metadata_and_lookahead
pub fn artifact_page_query(
    mut filter: Document,
    cursor: Option<&str>,
    limit: u16,
) -> ArtifactPageQuery {
    let (cursor, limit) = artifact_page_bounds(cursor, limit);
    if let Some(cursor) = cursor {
        filter.insert("_id", doc! {"$gt":cursor});
    }
    ArtifactPageQuery {
        filter,
        projection: artifact_metadata_projection(),
        sort: doc! {"_id":1},
        limit,
    }
}
