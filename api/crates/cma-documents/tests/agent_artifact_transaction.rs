use cma_documents::{
    agent_artifact_transaction::{finish_artifact_publication, retry_artifact_publication_body},
    document_artifacts::DocumentError,
    rules::{authority_replaced, CommitState},
};

#[test]
fn artifact_publication_body_retries_only_classified_driver_failures() {
    assert!(!retry_artifact_publication_body(false, false));
    assert!(retry_artifact_publication_body(true, false));
    assert!(retry_artifact_publication_body(false, true));
    assert!(retry_artifact_publication_body(true, true));
}

#[test]
fn artifact_publication_refuses_uncertain_commits() {
    assert_eq!(
        finish_artifact_publication(CommitState::Committed, "staged record"),
        Ok(Some("staged record"))
    );
    assert_eq!(
        finish_artifact_publication(CommitState::Retry, "staged record"),
        Ok(None)
    );
    for state in [CommitState::Unknown, CommitState::Failed] {
        assert_eq!(
            finish_artifact_publication(state, "staged record"),
            Err(DocumentError::Unavailable)
        );
    }
    assert_eq!(authority_replaced(0), Err(DocumentError::Conflict));
    assert_eq!(authority_replaced(1), Ok(()));
    assert_eq!(authority_replaced(2), Err(DocumentError::Conflict));
}
