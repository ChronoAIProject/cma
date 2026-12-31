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

#[test]
fn each_request_keeps_its_kind_and_name() {
    use cma_core_store::sandbox_storage::admission_names::{name_request, rules::NameMode};
    use layer2_core::sandbox::store::SandboxAdmissionName::{Allocate, Exact};

    let name = || "résearch".to_owned();
    assert_eq!(name_request(&Exact(name())), (NameMode::Exact, "résearch"));
    assert_eq!(
        name_request(&Allocate(name())),
        (NameMode::Allocate, "résearch")
    );
}

#[test]
fn an_exact_name_is_asked_once_and_an_allocation_in_order() {
    use cma_core_store::sandbox_storage::admission_names::rules::{
        first_candidate, name_step, NameCandidate, NameMode, NameStep,
    };

    // Returns every number that was asked, and how the search ended.
    let search = |mode, taken: &[u64], fails_at: Option<usize>| {
        let mut asked = first_candidate(mode);
        let mut seen = Vec::new();
        loop {
            let number = match asked {
                NameCandidate::Requested => 0,
                NameCandidate::Numbered(number) => number,
            };
            seen.push(number);
            let observed = if fails_at == Some(seen.len()) {
                Err("read failed")
            } else {
                Ok(taken.contains(&number).then_some(()))
            };
            match name_step(asked, number, observed) {
                Ok(NameStep::Next(next)) => asked = next,
                ended => return (seen, ended),
            }
        }
    };
    let free = |number| Ok(NameStep::Free(number));
    assert_eq!(search(NameMode::Exact, &[], None), (vec![0], free(0)));
    assert_eq!(
        search(NameMode::Exact, &[0], None),
        (vec![0], Ok(NameStep::Taken))
    );
    assert_eq!(search(NameMode::Allocate, &[], None), (vec![1], free(1)));
    assert_eq!(
        search(NameMode::Allocate, &[1, 2, 4], None),
        (vec![1, 2, 3], free(3))
    );
    let failed = Err("read failed");
    assert_eq!(search(NameMode::Exact, &[], Some(1)), (vec![0], failed));
    assert_eq!(
        search(NameMode::Allocate, &[1], Some(2)),
        (vec![1, 2], failed)
    );
    assert_eq!(
        name_step(
            NameCandidate::Numbered(u64::MAX),
            7,
            Ok::<_, &str>(Some(()))
        ),
        Ok(NameStep::Exhausted)
    );
}
