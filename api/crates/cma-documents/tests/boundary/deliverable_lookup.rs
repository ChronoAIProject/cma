use cma_documents::deliverable_lookup::{first_encoded_reference, first_matching_reference};
use std::cell::RefCell;

#[test]
fn deliverable_lookup_returns_the_first_observed_match() {
    let visits = RefCell::new(Vec::new());
    let observed = [None, Some("another"), Some("wanted"), Some("wanted")];
    let found = first_matching_reference(observed.len(), |index| {
        visits.borrow_mut().push(index);
        observed[index] == Some("wanted")
    });
    assert_eq!(found, Some(2));
    assert_eq!(visits.into_inner(), [0, 1, 2]);

    assert_eq!(
        first_matching_reference(0, |_| panic!("empty lookup")),
        None
    );
    assert_eq!(
        first_matching_reference(observed.len(), |index| observed[index] == Some("missing")),
        None
    );
}

#[test]
fn deliverable_lookup_compares_the_actual_encoded_id_in_order() {
    let observed = [None, Some("wanted-extra"), Some("wanted"), Some("wanted")];
    let visits = RefCell::new(Vec::new());
    let found = first_encoded_reference(observed.len(), "wanted", |index| {
        visits.borrow_mut().push(index);
        observed[index].map(str::to_owned)
    });
    assert_eq!(found, Some(2));
    assert_eq!(visits.into_inner(), [0, 1, 2]);

    assert_eq!(
        first_encoded_reference(observed.len(), "want", |index| observed[index].map(str::to_owned)),
        None
    );
    assert_eq!(first_encoded_reference(1, "", |_| None), None);
}
