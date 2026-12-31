use cma_documents::mongo_store::{CommitOutcome, MongoDocumentHooks};

#[path = "replica/fixtures.rs"]
mod fixtures;

#[path = "../src/mongo_store/test_hooks.rs"]
mod test_hooks;

#[path = "replica/listing.rs"]
mod listing;

#[path = "replica/source_admission.rs"]
mod source_admission;

#[path = "replica/grant_abort.rs"]
mod grant_abort;

#[path = "replica/quota_baseline.rs"]
mod quota_baseline;

#[path = "replica/deletion.rs"]
mod deletion;

#[path = "replica/source_commit.rs"]
mod source_commit;
