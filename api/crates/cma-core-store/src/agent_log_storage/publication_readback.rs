//! Receipt and predecessor point reads in the caller's existing snapshot.

use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession, Collection,
};

/// A receipt, aggregate or seal is addressed by its complete stored identity.
// formal: blocked — Apply snapshot read concern only for the caller's snapshot path. | MongoDB driver | unknown_commit_is_reconciled_from_original_receipt_after_later_head_advance
pub async fn read_point(
    source: &Collection<Document>,
    id: &str,
    session: &mut ClientSession,
    snapshot: bool,
) -> mongodb::error::Result<Option<Document>> {
    let query = source.find_one(doc! { "_id": id });
    let query = if snapshot {
        query.read_concern(ReadConcern::snapshot())
    } else {
        query
    };
    query.session(session).await
}
