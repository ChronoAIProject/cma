//! Pointer proofs are bound to one resolver's immutable keys and record authority.
use super::*;

pub(super) enum PointerRead {
    Restore,
    Current,
}

pub(in crate::channels) struct ValidatedPointer {
    id: ChannelId,
    pointer: ChannelPointer,
    kid: u8,
    keys: Arc<MasterKeyRing>,
    records: Arc<RecordClient>,
}
impl ValidatedPointer {
    pub(in crate::channels) fn id(&self) -> &ChannelId {
        &self.id
    }
    pub(super) fn pointer(&self) -> &ChannelPointer {
        &self.pointer
    }
    pub(super) fn kid(&self) -> u8 {
        self.kid
    }
    pub(super) fn belongs_to(&self, resolver: &ChannelResolver) -> bool {
        Arc::ptr_eq(&self.keys, &resolver.inner.keys)
            && Arc::ptr_eq(&self.records, &resolver.inner.records)
    }
}

impl ChannelResolver {
    pub(super) fn validated_pointer(
        &self,
        raw_id: &str,
        read: PointerRead,
    ) -> Result<Arc<ValidatedPointer>, ResolveError> {
        if let Some(proof) = self.inner.cache.validated_pointer(raw_id) {
            return if proof.belongs_to(self) {
                Ok(proof)
            } else {
                Err(ResolveError::Tampered)
            };
        }
        let id = ChannelId::new(raw_id).map_err(|_| ResolveError::Invalid)?;
        let opened = id
            .open(&self.inner.keys)
            .map_err(|error| match (read, error) {
                (PointerRead::Restore, OpenError::Format | OpenError::WrongKind) => {
                    ResolveError::Invalid
                }
                _ => ResolveError::Tampered,
            })?;
        self.inner
            .records
            .record_url(opened.payload.record_id.as_str())
            .map_err(|_| ResolveError::Invalid)?;
        if !self.inner.records.names_record(
            &opened.payload.record_url,
            opened.payload.record_id.as_str(),
        ) {
            return Err(ResolveError::Tampered);
        }
        Ok(Arc::new(ValidatedPointer {
            id,
            pointer: opened.payload,
            kid: opened.kid,
            keys: self.inner.keys.clone(),
            records: self.inner.records.clone(),
        }))
    }
}

#[cfg(test)]
#[path = "resolver_pointer_tests.rs"]
mod tests;
