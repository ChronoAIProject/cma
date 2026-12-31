use std::collections::VecDeque;
use std::future::ready;
use std::sync::{Arc, Mutex};

use cma_sandbox_ops::title_prepared::dispatch_fenced_title;
use layer2_core::sandbox::{
    AgentTitleGenerationError, AgentTitleGenerationResponse, PreparedAgentTitle,
};

struct Prepared {
    calls: Arc<Mutex<Vec<&'static str>>>,
    response: Result<AgentTitleGenerationResponse, AgentTitleGenerationError>,
}

#[async_trait::async_trait]
impl PreparedAgentTitle for Prepared {
    fn request_digest(&self) -> &str {
        "prepared-digest"
    }

    fn strategy(&self) -> &str {
        "prepared-strategy"
    }

    async fn dispatch(
        self: Box<Self>,
    ) -> Result<AgentTitleGenerationResponse, AgentTitleGenerationError> {
        self.calls.lock().unwrap().push("send");
        self.response
    }
}

#[tokio::test]
async fn title_dispatch_checks_original_custody_around_the_send() {
    let exact = AgentTitleGenerationResponse::new("Proposed title");
    let permanently_refused = AgentTitleGenerationError::permanent();
    let stale = AgentTitleGenerationError::unavailable();
    for (observations, response, expected, trace) in [
        (vec![false], Ok(exact.clone()), Err(stale), &["read"][..]),
        (
            vec![true],
            Err(permanently_refused),
            Err(permanently_refused),
            &["read", "send"][..],
        ),
        (
            vec![true, false],
            Ok(exact.clone()),
            Err(stale),
            &["read", "send", "read"][..],
        ),
        (
            vec![true, true],
            Ok(exact.clone()),
            Ok(exact.clone()),
            &["read", "send", "read"][..],
        ),
    ] {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let prepared = Box::new(Prepared {
            calls: calls.clone(),
            response,
        });
        let current = Mutex::new(VecDeque::from(observations));
        let actual = dispatch_fenced_title(prepared, || {
            calls.lock().unwrap().push("read");
            ready(
                current
                    .lock()
                    .unwrap()
                    .pop_front()
                    .expect("unexpected read"),
            )
        })
        .await;
        assert_eq!(actual, expected);
        assert_eq!(*calls.lock().unwrap(), trace);
        assert!(current.lock().unwrap().is_empty());
    }
}
