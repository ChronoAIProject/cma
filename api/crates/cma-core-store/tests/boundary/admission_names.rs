use cma_core_store::sandbox_storage::admission_names::rules::unoccupied_name;
use mongodb::bson::{doc, Document};

#[test]
fn name_availability_keeps_the_exact_candidate() {
    assert_eq!(
        unoccupied_name("research-2", None::<Document>),
        Some("research-2")
    );
    assert_eq!(
        unoccupied_name("research-2", Some(doc! { "_id": "held" })),
        None
    );
}

#[test]
fn live_lookup_keeps_both_identities_and_the_retired_marker() {
    use cma_core_store::sandbox_storage::admission_names::live_name_documents;
    use mongodb::bson::Bson;

    let (filter, projection) = live_name_documents("account", "research-2");
    assert_eq!(
        filter,
        doc! { "owner": "account", "name": "research-2", "retired_at": Bson::Null }
    );
    assert_eq!(projection, doc! { "_id": 1 });
}
