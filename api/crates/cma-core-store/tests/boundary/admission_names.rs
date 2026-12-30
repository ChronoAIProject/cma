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
