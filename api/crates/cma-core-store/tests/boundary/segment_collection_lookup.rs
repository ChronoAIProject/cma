use std::cell::Cell;

use cma_core_store::agent_log_segments::{collection_lookup, SegmentCollections};
use mongodb::{
    options::{Acknowledgment, ReadConcern},
    Client,
};

#[tokio::test]
async fn existing_handles_and_lazy_fallback_keep_exact_names_and_concerns() {
    let client = Client::with_uri_str("mongodb://127.0.0.1:27017")
        .await
        .unwrap();
    let handles = SegmentCollections::new(&client.database("cached_segments"));
    let fallback_resolutions = Cell::new(0);
    let resolve_agent_database = || {
        fallback_resolutions.set(fallback_resolutions.get() + 1);
        client.database("current_agent_database")
    };
    for name in [
        "agent_log_heads",
        "agent_log_segments",
        "agent_log_publications",
        "agent_log_projections",
        "agent_log_evidence",
        "agent_log_audits",
    ] {
        let handle = collection_lookup::collection(&handles, name, resolve_agent_database);
        assert_eq!(handle.namespace().db, "cached_segments");
        assert_eq!(handle.namespace().coll, name);
        assert_eq!(handle.read_concern(), Some(&ReadConcern::majority()));
        assert_eq!(
            handle.write_concern().unwrap().w,
            Some(Acknowledgment::Majority)
        );
    }
    assert_eq!(fallback_resolutions.get(), 0);

    for name in ["agent_log_active_proofs_v1", "Agent_log_heads"] {
        let handle = collection_lookup::collection(&handles, name, resolve_agent_database);
        assert_eq!(handle.namespace().db, "current_agent_database");
        assert_eq!(handle.namespace().coll, name);
        assert_eq!(handle.read_concern(), Some(&ReadConcern::majority()));
        assert_eq!(
            handle.write_concern().unwrap().w,
            Some(Acknowledgment::Majority)
        );
    }
    assert_eq!(fallback_resolutions.get(), 2);
}
