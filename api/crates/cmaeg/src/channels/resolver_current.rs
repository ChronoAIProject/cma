//! Fresh channel authority and durable partition assignment storage.
use super::*;

impl ChannelResolver {
    /// Read current storage authority; only identical authenticated bytes reuse decoding.
    pub async fn resolve_current(
        &self,
        raw_id: &str,
    ) -> Result<Arc<ResolvedChannel>, ResolveError> {
        let proof = self.validated_pointer(raw_id, pointer::PointerRead::Current)?;
        tokio::time::timeout(self.inner.config.restore_timeout, self.fetch(proof, false))
            .await
            .unwrap_or(Err(ResolveError::Unavailable))
            .map(|decoded| decoded.channel)
    }
    pub(crate) fn profile_assignment_store(
        &self,
    ) -> Result<crate::replicas::store::Store, ResolveError> {
        crate::replicas::store::Store::new((*self.inner.records).clone(), self.inner.keys.clone())
            .map_err(|_| ResolveError::Unavailable)
    }
}
