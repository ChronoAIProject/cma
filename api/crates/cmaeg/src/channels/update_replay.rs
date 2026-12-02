//! Bounded, sealed receipts for committed full channel updates.
use super::{
    definition::hash_secret,
    management::{seal_definition, ManagementError},
};
use cmaeg_core::{
    channel::{ChannelDefinition, ChannelUpdateReceipt},
    profile::canonical_json,
    seal::MasterKeyRing,
    ValidationError,
};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

const RECEIPT_TTL_SECONDS: u64 = 10 * 60;
const MAX_RECEIPTS: usize = 8;
const MAX_RESULT_BYTES: usize = 12 * 1024;
const INTENT_PREFIX: &str = "channel-put-v1:";

pub(crate) struct Replay {
    key_hash: String,
    intent: String,
}

impl Replay {
    pub(crate) fn new(key: &str, body: Value) -> Self {
        Self {
            key_hash: hash_secret(key),
            intent: format!(
                "{INTENT_PREFIX}{}",
                hash_secret(&canonical_json(json!([key, body])))
            ),
        }
    }

    pub(super) fn fingerprint(&self) -> String {
        self.intent.clone()
    }

    pub(super) fn retained_intent(definition: &ChannelDefinition) -> bool {
        definition
            .mutation
            .as_ref()
            .is_some_and(|mutation| Self::is_keyed_fingerprint(&mutation.fingerprint))
    }

    pub(super) fn is_keyed_fingerprint(fingerprint: &str) -> bool {
        fingerprint.starts_with(INTENT_PREFIX)
    }

    pub(super) fn find(
        &self,
        definition: &ChannelDefinition,
        expected: u64,
        actual: u64,
    ) -> Result<Option<Value>, ManagementError> {
        let now = now()?;
        let Some(receipt) = definition
            .secrets
            .update_receipts
            .iter()
            .find(|receipt| receipt.key_hash == self.key_hash && receipt.expires_at > now)
        else {
            return Ok(None);
        };
        if receipt.intent != self.intent {
            return Err(ManagementError::Conflict {
                expected,
                actual: Some(actual),
            });
        }
        Ok(Some(receipt.result.clone()))
    }

    pub(super) fn prepare(
        &self,
        keys: &MasterKeyRing,
        retained: &mut ChannelDefinition,
        desired: &mut ChannelDefinition,
        render: &(dyn Fn(&ChannelDefinition, u64) -> Result<Value, ManagementError> + Sync),
    ) -> Result<Value, ManagementError> {
        let now = now()?;
        retained
            .secrets
            .update_receipts
            .retain(|receipt| receipt.expires_at > now);
        if retained.secrets.update_receipts.len() >= MAX_RECEIPTS {
            return Err(capacity());
        }
        desired
            .secrets
            .update_receipts
            .clone_from(&retained.secrets.update_receipts);
        let mut largest = desired.clone();
        largest.version = u64::MAX;
        // The binding encoder retains at most this fixed capability token.
        if largest.provider.capabilities.is_empty() {
            largest.provider.capabilities =
                vec![crate::providers::trace_contract::CAPABILITY.into()];
        }
        let result = render(&largest, u64::MAX)?;
        if canonical_json(result.clone()).len() > MAX_RESULT_BYTES {
            return Err(capacity());
        }
        largest
            .secrets
            .update_receipts
            .push(self.receipt(u64::MAX, result.clone()));
        seal_definition(keys, &largest)?;
        Ok(result)
    }

    pub(super) fn complete(
        &self,
        definition: &mut ChannelDefinition,
        mut result: Value,
        version: u64,
    ) -> Result<Value, ManagementError> {
        // The projection captured before the effect already has room for the
        // negotiated binding and the largest possible version.
        result["version"] = json!(version);
        result["definition"]["version"] = json!(version);
        result["provider"]["level"] = json!(definition.provider.level);
        result["definition"]["provider"] = json!(definition.provider);
        let expires = now()?.saturating_add(RECEIPT_TTL_SECONDS);
        definition
            .secrets
            .update_receipts
            .push(self.receipt(expires, result.clone()));
        Ok(result)
    }

    fn receipt(&self, expires_at: u64, result: Value) -> ChannelUpdateReceipt {
        ChannelUpdateReceipt {
            key_hash: self.key_hash.clone(),
            intent: self.intent.clone(),
            expires_at,
            result,
        }
    }
}

fn now() -> Result<u64, ManagementError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_secs())
        .map_err(|_| ManagementError::Internal("channel receipt clock unavailable".into()))
}

fn capacity() -> ManagementError {
    ManagementError::Invalid(ValidationError::new(
        "/headers/Idempotency-Key",
        "channel update receipt capacity exceeded",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_receipts_cannot_replay_and_release_capacity() {
        let keys = MasterKeyRing::parse(&format!("1:{}", "A".repeat(43))).unwrap();
        let replay = Replay::new("original", json!({"expected_version": 1}));
        let mut channel: ChannelDefinition = serde_json::from_str(include_str!(
            "../../../cmaeg-core/tests/fixtures/channel.json"
        ))
        .unwrap();
        let result = json!({"version": 2});
        channel.secrets.update_receipts = (0..MAX_RECEIPTS)
            .map(|index| {
                Replay::new(&index.to_string(), json!({}))
                    .receipt(now().unwrap() + RECEIPT_TTL_SECONDS, result.clone())
            })
            .collect();
        let response = |_: &ChannelDefinition, _| Ok(result.clone());
        let mut desired = channel.clone();
        assert!(matches!(
            replay.prepare(&keys, &mut channel, &mut desired, &response),
            Err(ManagementError::Invalid(_))
        ));
        assert_eq!(channel.secrets.update_receipts.len(), MAX_RECEIPTS);

        channel.secrets.update_receipts[0] = replay.receipt(now().unwrap(), result.clone());
        assert!(replay.find(&channel, 1, 2).unwrap().is_none());
        assert_eq!(
            replay
                .prepare(&keys, &mut channel, &mut desired, &response)
                .unwrap(),
            result
        );
        assert_eq!(channel.secrets.update_receipts.len(), MAX_RECEIPTS - 1);
        assert_eq!(
            desired.secrets.update_receipts,
            channel.secrets.update_receipts
        );
        assert!(matches!(
            replay.prepare(&keys, &mut channel, &mut desired, &|_, _| {
                Ok(json!({"large": "x".repeat(MAX_RESULT_BYTES)}))
            }),
            Err(ManagementError::Invalid(_))
        ));
    }
}
