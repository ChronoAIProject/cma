use cma_operation_runner::fenced_timeout::create_publication_parent_rules::{
    create_publication_parent, CreatePublicationParent, CreatePublicationParentStep,
};
use cma_operation_runner::fenced_timeout::Confirmed;

#[test]
fn only_an_applied_write_and_the_exact_parent_allow_companions() {
    use CreatePublicationParent::{Decoded, Written};
    use CreatePublicationParentStep::{Conflict, Decode, Publish, Return};

    let same = |left: &u64, right: &u64| left == right;
    let plan = create_publication_parent::<u64, u64, _>;
    for (write, snapshot, expected) in [
        (Confirmed::Applied(()), Some(17), Decode(17)),
        (Confirmed::Applied(()), None, Conflict),
        (
            Confirmed::Replayed(()),
            Some(17),
            Return(Confirmed::Replayed(())),
        ),
        (
            Confirmed::StaleFence,
            Some(17),
            Return(Confirmed::StaleFence),
        ),
        (Confirmed::Superseded, None, Return(Confirmed::Superseded)),
    ] {
        assert_eq!(plan(Written { write, snapshot }, same), expected);
    }
    assert_eq!(
        plan(
            Decoded {
                original: &17,
                retained: &17
            },
            same
        ),
        Publish
    );
    assert_eq!(
        plan(
            Decoded {
                original: &17,
                retained: &18
            },
            same
        ),
        Conflict
    );
}
