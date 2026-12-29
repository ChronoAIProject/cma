use cma_am_mongo_primitives::transactions::{
    commit_with, CommitFailure, CommitOperation, CommitResolution,
};
use std::{collections::VecDeque, sync::Arc};

struct ReplyError(Arc<i32>);

struct CommitReplies(VecDeque<Result<(), CommitFailure<ReplyError>>>);

impl CommitOperation for CommitReplies {
    type Error = ReplyError;

    async fn commit(&mut self) -> Result<(), CommitFailure<Self::Error>> {
        self.0.pop_front().expect("unexpected commit call")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reply {
    Success,
    Transient,
    Failed,
    Unknown,
}

#[tokio::test]
async fn commit_returns_the_original_terminal_reply() {
    use Reply::{Failed, Success, Transient, Unknown};

    fn assert_send<T: Send>(_: &T) {}

    for (unknown_prefix, last, expected) in [
        (0, Success, Success),
        (0, Transient, Transient),
        (0, Failed, Failed),
        (1, Transient, Unknown),
        (2, Failed, Unknown),
        (3, Success, Success),
        (4, Success, Success),
        (4, Transient, Unknown),
        (4, Failed, Unknown),
        (4, Unknown, Unknown),
    ] {
        // Equal values on separate allocations expose returning an earlier reply.
        let terminal = Arc::new(-73);
        let mut replies = VecDeque::new();
        for _ in 0..unknown_prefix {
            replies.push_back(Err(CommitFailure::Unknown(ReplyError(Arc::new(-73)))));
        }
        let error = ReplyError(Arc::clone(&terminal));
        replies.push_back(match last {
            Success => Ok(()),
            Transient => Err(CommitFailure::Transient(error)),
            Failed => Err(CommitFailure::Failed(error)),
            Unknown => Err(CommitFailure::Unknown(error)),
        });
        // Leave a successful reply after the terminal outcome to detect an extra call.
        replies.push_back(Ok(()));
        let mut operation = CommitReplies(replies);
        let future = commit_with(&mut operation);
        assert_send(&future);
        let (reply, original) = match future.await {
            CommitResolution::Committed => (Success, None),
            CommitResolution::Retry(error) => (Transient, Some(error)),
            CommitResolution::Failed(error) => (Failed, Some(error)),
            CommitResolution::Unknown(error) => (Unknown, Some(error)),
        };
        assert_eq!(reply, expected, "prefix {unknown_prefix}, reply {last:?}");
        if let Some(ReplyError(original)) = original {
            assert!(Arc::ptr_eq(&original, &terminal));
            assert_eq!(*original, -73);
        }
        assert_eq!(operation.0.len(), 1);
        assert!(matches!(operation.0.front(), Some(Ok(()))));
    }
}
