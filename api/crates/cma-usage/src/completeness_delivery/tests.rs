use super::*;

#[test]
fn retained_statement_bytes_and_conflict_disposition() {
    assert!(claim_statement_guard(false, None, "current"));
    assert!(claim_statement_guard(false, Some("current"), "current"));
    assert!(!claim_statement_guard(false, Some("current"), "later"));
    assert!(!claim_statement_guard(true, Some("current"), "current"));
    assert_eq!(first_difference(b"abc", b"ab"), Some(2));
    assert_eq!(first_difference(b"abc", b"axc"), Some(1));
    let check = |encoded, computed_digest| {
        frozen_statement(
            StatementIdentity {
                id: b"statement",
                namespace: b"namespace",
            },
            FrozenStatement {
                identity: StatementIdentity {
                    id: b"statement",
                    namespace: b"namespace",
                },
                digest: b"digest",
                computed_digest,
                canonical: b"{\"revision\":1}",
                encoded,
            },
        )
    };
    assert_eq!(
        check(b"{\"revision\":1}", b"digest"),
        Some(b"{\"revision\":1}".as_slice())
    );
    assert_eq!(check(b"{\"revision\":2}", b"digest"), None);
    assert_eq!(check(b"{\"revision\":1}", b"wrong"), None);
    assert!(matches!(
        delivery_disposition(StatementDelivery::Conflict),
        StatementDisposition::HoldStream
    ));
    assert!(matches!(
        delivery_disposition(StatementDelivery::Invalid),
        StatementDisposition::HoldStatement
    ));
    assert!(matches!(
        delivery_disposition(StatementDelivery::Retry),
        StatementDisposition::Retry
    ));
}
