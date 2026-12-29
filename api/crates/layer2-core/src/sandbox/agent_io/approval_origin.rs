//! Verified caller for this request only. Never part of a command or receipt.
use std::future::Future;

#[derive(Clone)]
pub enum ApprovalOrigin {
    Person,
    /// The signed or introspected parent ID is required. A digest can also
    /// identify material supplied by an owner under a local ID.
    AgentKey {
        id: Option<String>,
        sha256: Option<String>,
    },
}

tokio::task_local! {
    static ORIGIN: ApprovalOrigin;
}

impl ApprovalOrigin {
    pub fn current() -> Option<Self> {
        ORIGIN.try_with(Clone::clone).ok()
    }

    pub async fn scope<F: Future>(self, work: F) -> F::Output {
        ORIGIN.scope(self, work).await
    }

    /// Copy the verified origin before a spawned admission leaves this request.
    pub fn retain<F: Future>(work: F) -> impl Future<Output = F::Output> {
        let origin = Self::current();
        async move {
            match origin {
                Some(origin) => origin.scope(work).await,
                None => work.await,
            }
        }
    }
}
