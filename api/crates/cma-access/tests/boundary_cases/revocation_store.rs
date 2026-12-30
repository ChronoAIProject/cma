use bson::doc;
use cma_access::{
    revocation_store::pending_revocation_query,
    revocations::{
        member_page_check_tail, require_member_page_end, require_member_page_ordinal,
        ExecutionError,
    },
};
use cma_runtime_wire::resource_execution_protocol::Digest;

#[test]
fn pending_queries_preserve_phase_cursor_and_limit() {
    let initial = pending_revocation_query(None, 1).unwrap();
    assert_eq!(initial.filter, doc! {"phase":"pending"});
    assert_eq!(initial.sort, doc! {"_id":1});
    assert_eq!(initial.limit, 1);

    let cursor_text = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let digest = Digest::new(cursor_text).unwrap();
    let next = pending_revocation_query(Some(&digest), 32).unwrap();
    assert_eq!(
        next.filter,
        doc! {"phase":"pending", "_id":{"$gt":cursor_text}}
    );
    assert_eq!(next.sort, doc! {"_id":1});
    assert_eq!(next.limit, 32);
    for limit in [0, 33] {
        assert!(matches!(
            pending_revocation_query(Some(&digest), limit),
            Err(ExecutionError::Capacity)
        ));
    }
}

#[test]
fn member_pages_require_exact_ordinals_and_a_complete_tail() {
    assert_eq!(require_member_page_ordinal(Some(3), 3), Ok(()));
    assert_eq!(
        require_member_page_ordinal(Some(3), 2),
        Err(ExecutionError::Corrupt)
    );
    assert_eq!(
        require_member_page_ordinal(None, 3),
        Err(ExecutionError::Corrupt)
    );
    assert!(!member_page_check_tail(2, 2));
    assert!(member_page_check_tail(1, 2));
    assert_eq!(require_member_page_end(None), Ok(()));
    assert_eq!(
        require_member_page_end(Some(3)),
        Err(ExecutionError::Corrupt)
    );
}
