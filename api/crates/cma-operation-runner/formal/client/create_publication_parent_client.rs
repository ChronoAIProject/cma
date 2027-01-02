use cma_operation_runner::fenced_timeout::create_publication_parent_rules::{
    create_publication_parent, CreatePublicationParent, CreatePublicationParentStep,
};
use cma_operation_runner::fenced_timeout::Confirmed;
use vstd::prelude::*;

verus! {

pub fn check_create_publication_parent(write: Confirmed<()>, row: u64, original: &u64, retained: &u64) {
    let same = |left: &u64, right: &u64| -> (equal: bool) ensures equal == (*left == *right) {
        *left == *right
    };
    let selected = create_publication_parent(
        CreatePublicationParent::Written { write, snapshot: Some(row) }, same,
    );
    let absent = create_publication_parent::<u64, _, _>(
        CreatePublicationParent::Written { write: Confirmed::Applied(()), snapshot: None }, same,
    );
    let replay = create_publication_parent::<u64, _, _>(
        CreatePublicationParent::Written { write: Confirmed::Replayed(()), snapshot: None }, same,
    );
    let decoded = create_publication_parent::<u64, _, _>(
        CreatePublicationParent::Decoded { original, retained }, same,
    );
    let exact = create_publication_parent::<u64, _, _>(
        CreatePublicationParent::Decoded { original, retained: original }, same,
    );
    assert((!(write is Applied) ==> selected == CreatePublicationParentStep::Return(write)) && (write is Applied ==> selected == CreatePublicationParentStep::Decode(row)) && absent is Conflict && (replay matches CreatePublicationParentStep::Return(confirmed) && confirmed is Replayed) && (decoded is Publish <==> *original == *retained) && exact is Publish); // checks create_publication_parent_result with create_publication_parent_client::check_create_publication_parent in fenced_timeout::create_publication_parent::only_an_applied_write_and_the_exact_parent_allow_companions
}

}
