use super::removal_rules::{abort_removal, confirmed_removal};
use cma_kit_mongo::transactions::CommitResolution;

#[test]
fn companion_erasure_publishes_only_the_acknowledged_delete_count() {
    use CommitResolution::{Committed, Failed, Retry, Unknown};
    assert_eq!(confirmed_removal::<(), _>(Committed, 9), Some(9));
    assert_eq!(confirmed_removal::<(), _>(Committed, 0), Some(0));
    assert_eq!(confirmed_removal(Unknown(()), 9), None);
    assert_eq!(confirmed_removal(Retry(()), 9), None);
    assert_eq!(confirmed_removal(Failed(()), 9), None);
}

#[test]
fn execution_removal_preserves_the_staging_and_commit_results() {
    use cma_kit_mongo::transactions::CommitResolution::*;

    let counts = std::collections::BTreeMap::from([("effects", 4_u64), ("members", 7)]);
    assert!(abort_removal(&Err::<(), _>("staging error")));
    assert!(!abort_removal(&Ok::<_, &str>(&counts)));
    assert_eq!(
        confirmed_removal::<(), _>(Committed, &counts),
        Some(&counts)
    );
    assert_eq!(confirmed_removal(Unknown(()), &counts), None);
}
