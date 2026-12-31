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

#[test]
fn lookup_failure_cannot_confirm_or_skip_the_candidate() {
    use cma_core_store::sandbox_storage::admission_names::rules::name_lookup_result;

    assert_eq!(
        name_lookup_result("résearch-2", Ok::<Option<Document>, &str>(None)),
        Ok(Some("résearch-2"))
    );
    assert_eq!(
        name_lookup_result(
            "résearch-2",
            Ok::<_, &str>(Some(doc! { "_id": "existing" }))
        ),
        Ok(None)
    );
    assert_eq!(
        name_lookup_result("résearch-2", Err::<Option<Document>, _>("read failed")),
        Err("read failed")
    );
}
