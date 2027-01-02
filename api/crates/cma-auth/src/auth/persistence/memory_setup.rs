//! Setup and direct subject fixtures for the in-memory store.
use super::*;

impl MemoryAuthStore {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn login_attempt_count(&self) -> usize {
        self.attempts.lock().await.len()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_refresh_completion_gate(
        mut self,
        generation: u64,
        entered: Arc<tokio::sync::Semaphore>,
        release: Arc<tokio::sync::Semaphore>,
    ) -> Self {
        self.refresh_completion = Some(RefreshCompletionGate {
            generation,
            entered,
            release,
        });
        self
    }

    pub fn set_unavailable(&self, unavailable: bool) {
        self.unavailable.store(unavailable, Ordering::SeqCst);
    }

    pub async fn put_subject(&self, state: SubjectAuthState) -> Result<(), StoreError> {
        self.available()?;
        state.validate()?;
        self.subjects
            .lock()
            .await
            .insert(state.subject.clone(), state);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) async fn remove_subject(&self, subject: &SubjectId) {
        let mut marks = self.marks.lock().await;
        marks.remove(subject);
        self.subjects.lock().await.remove(subject);
    }
}
