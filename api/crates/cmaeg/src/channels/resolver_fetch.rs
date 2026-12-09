//! Reuse decoding only after a fresh read proves the exact authenticated record.
use super::*;
use crate::channels::cache::DecodedChannel;
use cmaeg_core::seal::open_blob;

impl ChannelResolver {
    pub(super) async fn fetch(
        &self,
        proof: Arc<ValidatedPointer>,
        refresh_loaded_at: bool,
    ) -> Result<DecodedChannel, ResolveError> {
        if !proof.belongs_to(self) {
            return Err(ResolveError::Tampered);
        }
        let (id, pointer) = (proof.id(), proof.pointer());
        let read = self
            .inner
            .records
            .read_by_id(pointer.record_id.as_str())
            .map_err(record_error)?;
        let record = read.await.map_err(record_error)?;
        if let Some(decoded) = self
            .inner
            .cache
            .decoded(id.as_str(), record.version, &record.blob)
        {
            if let Some(kid) = decoded.rekey_kid {
                tracing::info!(kid, "restored channel blob needs rekey");
            }
            self.inner.observer.observed(&pointer.record_id, id);
            return Ok(DecodedChannel {
                proof,
                channel: if refresh_loaded_at {
                    Arc::new(ResolvedChannel {
                        loaded_at: Instant::now(),
                        ..(*decoded.channel).clone()
                    })
                } else {
                    decoded.channel.clone()
                },
                ciphertext: record.blob,
                rekey_kid: decoded.rekey_kid,
            });
        }
        let opened = open_blob(&self.inner.keys, &record.blob)
            .map_err(|_| ResolveError::InvalidDefinition)?;
        if opened.needs_rekey {
            tracing::info!(kid = opened.kid, "restored channel blob needs rekey");
        }
        let mut definition: ChannelDefinition =
            serde_json::from_slice(&opened.payload).map_err(|_| ResolveError::InvalidDefinition)?;
        definition
            .validate()
            .map_err(|_| ResolveError::InvalidDefinition)?;
        if definition.record_id != pointer.record_id
            || definition.profile_digest != definition.profile.digest()
        {
            return Err(ResolveError::InvalidDefinition);
        }
        validate_consumers(&definition)?;
        if definition
            .creation
            .as_ref()
            .is_some_and(|value| !value.ready)
        {
            return Err(ResolveError::CreationPending);
        }
        let agent_key_hash = decode_key_hash(&definition.secrets.agent_key_hash)?;
        let mut consumer_keys = vec![(ConsumerId::default_consumer(), agent_key_hash)];
        for consumer in definition
            .routing
            .iter()
            .flat_map(|routing| &routing.consumers)
        {
            consumer_keys.push((
                consumer.id.clone(),
                decode_key_hash(&consumer.agent_key_hash)?,
            ));
        }
        definition.version = record.version;
        self.inner.observer.observed(&pointer.record_id, id);
        let channel = Arc::new(ResolvedChannel {
            id: id.clone(),
            pointer: pointer.clone(),
            definition,
            agent_key_hash,
            consumer_keys,
            loaded_at: Instant::now(),
            version: record.version,
        });
        let decoded = DecodedChannel {
            proof,
            channel,
            ciphertext: record.blob,
            rekey_kid: opened.needs_rekey.then_some(opened.kid),
        };
        Ok(decoded)
    }
}

fn record_error(error: RecordError) -> ResolveError {
    match error {
        RecordError::NotFound => ResolveError::NotFound,
        _ => ResolveError::Unavailable,
    }
}
