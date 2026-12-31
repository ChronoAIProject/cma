use cma_usage::{
    allocated_project_rules::ProjectCommit, measured_transaction_rules::measured_transaction_finish,
};

#[test]
fn measured_commit_keeps_the_original_value_or_error() {
    assert_eq!(
        measured_transaction_finish(ProjectCommit::<&str>::Committed, vec![17, 19]),
        Some(Ok(vec![17, 19]))
    );
    assert_eq!(
        measured_transaction_finish(ProjectCommit::<&str>::Retry, vec![17, 19]),
        None
    );
    assert_eq!(
        measured_transaction_finish(ProjectCommit::Failed("failed commit"), vec![17, 19]),
        Some(Err("failed commit"))
    );
}
