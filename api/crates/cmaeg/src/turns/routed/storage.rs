use super::{model::*, Journal};
use crate::records::{RecordError, RecordValue};
use cmaeg_core::{
    ids::RecordId,
    profile::canonical_json,
    seal::{open_interaction, seal_interaction, MAX_BLOB_BYTES},
};
use ring::digest::{digest, SHA256};
use serde::{de::DeserializeOwned, Serialize};

pub(super) fn bytes(value: &impl Serialize) -> Result<Vec<u8>, ExecutionError> {
    Ok(
        canonical_json(serde_json::to_value(value).map_err(|_| ExecutionError::Invalid)?)
            .into_bytes(),
    )
}
pub(super) fn hash(value: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = digest(&SHA256, value);
    let mut encoded = String::with_capacity(64);
    for byte in digest.as_ref() {
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 15)]));
    }
    encoded
}
#[path = "storage_identifier.rs"]
mod identifier;
pub(super) use identifier::identifier;

enum EncodedRecord {
    Canonical(Vec<u8>),
    Direct(Vec<u8>),
}
impl EncodedRecord {
    fn plaintext(&self) -> &[u8] {
        match self {
            Self::Canonical(bytes) | Self::Direct(bytes) => bytes,
        }
    }
    fn matches(&self, stored: &serde_json::Value) -> Result<bool, ExecutionError> {
        let observed = bytes(stored)?;
        Ok(match self {
            Self::Canonical(expected) => &observed == expected,
            Self::Direct(plaintext) => {
                let expected: serde_json::Value =
                    serde_json::from_slice(plaintext).map_err(|_| ExecutionError::Invalid)?;
                observed == bytes(&expected)?
            }
        })
    }
}

impl Journal {
    pub(super) async fn read<T: DeserializeOwned>(
        &self,
        id: &str,
    ) -> Result<Option<(T, u64)>, ExecutionError> {
        let Some(record) = self.read_record(id).await? else {
            return Ok(None);
        };
        Ok(Some((self.decode_record(id, &record)?, record.version)))
    }

    pub(super) async fn read_record(
        &self,
        id: &str,
    ) -> Result<Option<RecordValue>, ExecutionError> {
        let read = self
            .records
            .read_by_id(id)
            .map_err(|_| ExecutionError::Invalid)?;
        match read.await {
            Ok(value) => Ok(Some(value)),
            Err(RecordError::NotFound) => Ok(None),
            Err(_) => Err(ExecutionError::Unavailable),
        }
    }

    pub(super) fn decode_record<T: DeserializeOwned>(
        &self,
        id: &str,
        record: &RecordValue,
    ) -> Result<T, ExecutionError> {
        let bytes = open_interaction(&self.keys, id, &record.blob)
            .map_err(|_| ExecutionError::Corrupt)?
            .payload;
        serde_json::from_slice(&bytes).map_err(|_| ExecutionError::Corrupt)
    }
    pub(super) async fn write(
        &self,
        id: &str,
        owner: &str,
        retained_until: i64,
        value: &impl Serialize,
        expected: Option<u64>,
    ) -> Result<u64, ExecutionError> {
        self.write_with_receipt(id, owner, retained_until, value, expected)
            .await
            .map(|(version, _)| version)
    }

    pub(super) async fn write_with_receipt(
        &self,
        id: &str,
        owner: &str,
        retained_until: i64,
        value: &impl Serialize,
        expected: Option<u64>,
    ) -> Result<(u64, Vec<u8>), ExecutionError> {
        self.send_encoded(id, owner, retained_until, expected, || {
            bytes(value).map(EncodedRecord::Canonical)
        })
        .await
    }

    pub(super) async fn write_target_state_receipt(
        &self,
        state: &TargetState,
        expected: Option<u64>,
    ) -> Result<(u64, Vec<u8>), ExecutionError> {
        self.write_direct_receipt(
            &state.id,
            &state.owner,
            state.retained_until,
            state,
            expected,
        )
        .await
    }

    pub(super) async fn write_direct(
        &self,
        id: &str,
        owner: &str,
        retained_until: i64,
        value: &impl Serialize,
        expected: Option<u64>,
    ) -> Result<u64, ExecutionError> {
        self.write_direct_receipt(id, owner, retained_until, value, expected)
            .await
            .map(|(version, _)| version)
    }

    async fn write_direct_receipt(
        &self,
        id: &str,
        owner: &str,
        retained_until: i64,
        value: &impl Serialize,
        expected: Option<u64>,
    ) -> Result<(u64, Vec<u8>), ExecutionError> {
        self.send_encoded(id, owner, retained_until, expected, || {
            serde_json::to_vec(value)
                .map(EncodedRecord::Direct)
                .map_err(|_| ExecutionError::Invalid)
        })
        .await
    }

    async fn send_encoded(
        &self,
        id: &str,
        owner: &str,
        retained_until: i64,
        expected: Option<u64>,
        encode: impl FnOnce() -> Result<EncodedRecord, ExecutionError>,
    ) -> Result<(u64, Vec<u8>), ExecutionError> {
        let next_version = expected
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(ExecutionError::Corrupt)?;
        let encoded = encode()?;
        let plaintext = encoded.plaintext();
        if plaintext.len() > MAX_BLOB_BYTES {
            return Err(ExecutionError::Invalid);
        }
        let sealed =
            seal_interaction(&self.keys, id, plaintext).map_err(|_| ExecutionError::Unavailable)?;
        let result = self
            .records
            .put_expiring(
                &RecordId::new(id).map_err(|_| ExecutionError::Invalid)?,
                owner,
                &sealed,
                expected,
                Some(retained_until),
            )
            .await;
        match result {
            Ok(version) if version == next_version => Ok((version, sealed)),
            Ok(_) => Err(ExecutionError::Corrupt),
            Err(
                RecordError::Conflict { .. }
                | RecordError::Unavailable(_)
                | RecordError::Malformed(_),
            ) => {
                // A lost CAS response is success only when the exact next value
                // and expected next version are visible. Never infer ownership.
                match self.read_record(id).await {
                    Ok(Some(record)) => {
                        match self.decode_record::<serde_json::Value>(id, &record) {
                            Ok(stored)
                                if record.version == next_version
                                    && encoded.matches(&stored)? =>
                            {
                                Ok((record.version, record.blob))
                            }
                            Ok(_) => Err(ExecutionError::LostLease),
                            Err(_) => Err(ExecutionError::Uncertain),
                        }
                    }
                    _ => Err(ExecutionError::Uncertain),
                }
            }
            Err(_) => Err(ExecutionError::Unavailable),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn retained_hashes_and_identifiers_keep_their_original_bytes() {
        for data in [
            Vec::new(),
            b"abc".to_vec(),
            (0..=255).cycle().take(8193).collect(),
        ] {
            assert_eq!(hash(&data), format!("{:x}", Sha256::digest(&data)));
        }
        for value in [
            serde_json::json!(null),
            serde_json::json!({"z":[1,{"b":false,"a":true}],"a":"text"}),
        ] {
            let digest =
                Sha256::digest(bytes(&("ordinary-route-execution-body-v1", &value)).unwrap());
            let mut original: [u8; 16] = digest[..16].try_into().unwrap();
            original[6] = (original[6] & 0x0f) | 0x40;
            original[8] = (original[8] & 0x3f) | 0x80;
            assert_eq!(
                identifier(&value),
                uuid::Uuid::from_bytes(original).to_string()
            );
        }
    }

    #[test]
    fn tuple_identifiers_keep_canonical_bytes() {
        for value in [
            ("quoted\"\\\n界", "", 0_u64, i64::MIN, 0_usize),
            ("a", "z", u64::MAX, i64::MAX, usize::MAX),
        ] {
            let encoded = serde_json::to_vec(&("ordinary-route-execution-body-v1", value)).unwrap();
            assert_eq!(
                encoded,
                bytes(&("ordinary-route-execution-body-v1", value)).unwrap()
            );
            assert_eq!(
                identifier(&value),
                identifier(&serde_json::to_value(value).unwrap())
            );
        }
    }

    #[tokio::test]
    async fn direct_target_plaintext_preserves_canonical_fields_and_readback_receipts() {
        use crate::turns::routed::test_support::{fixture, supported, Setup};

        let setup = Setup::new(supported()).await;
        let lease = setup.prepared().await;
        let record = setup
            .journal()
            .read_record(&lease.state.id)
            .await
            .unwrap()
            .unwrap();
        let plaintext = open_interaction(&fixture::keys(), &lease.state.id, &record.blob)
            .unwrap()
            .payload;
        assert_eq!(plaintext, serde_json::to_vec(&lease.state).unwrap());
        let value: serde_json::Value = serde_json::from_slice(&plaintext).unwrap();
        assert_eq!(bytes(&value).unwrap(), bytes(&lease.state).unwrap());
        let mut restored: TargetState = serde_json::from_slice(&plaintext).unwrap();
        restored.version = record.version;
        assert_eq!(restored, lease.state);

        let pretty = seal_interaction(
            &fixture::keys(),
            &lease.state.id,
            &serde_json::to_vec_pretty(&value).unwrap(),
        )
        .unwrap();
        setup
            .server
            .memory
            .rows
            .lock()
            .unwrap()
            .get_mut(&lease.state.id)
            .unwrap()
            .blob = pretty.clone();
        // Repeating the previous CAS can confirm the exact next value despite
        // fresh encryption and different JSON key order/formatting.
        let (version, confirmed) = setup
            .journal()
            .write_target_state_receipt(&lease.state, Some(lease.state.version - 1))
            .await
            .unwrap();
        assert_eq!(version, lease.state.version);
        assert_eq!(confirmed, pretty);
        setup.server.change(&lease.state.id, |value| {
            value["request_hash"] = "changed".into()
        });
        assert_eq!(
            setup
                .journal()
                .write_target_state_receipt(&lease.state, Some(lease.state.version - 1),)
                .await,
            Err(ExecutionError::LostLease)
        );
    }

    #[tokio::test]
    async fn direct_target_encoding_preserves_nested_delivery_and_preparation_values() {
        use crate::turns::routed::{
            delivery_tests::{accepted, command, effect, lane},
            test_support::{recovery_frame, supported, Setup},
        };
        let setup = Setup::new(supported()).await;
        let mut lease = accepted(&setup).await;
        let (delivery, mut commands) = lane(&setup);
        let frame = recovery_frame("resp_1", 0, false);
        let (result, ()) = tokio::join!(
            delivery.deliver_frame(
                &setup.plan.identity,
                &setup.target().id,
                &mut lease,
                &frame,
                effect()
            ),
            async {
                let reply = command(&mut commands).await;
                let _permit = reply.gate.attempt().await.unwrap();
                assert!(reply.gate.commit());
                reply
                    .receipt
                    .send(crate::delivery::durable::receipt_for(
                        crate::delivery::intents::DeliveryOutcome::Confirmed {
                            platform_message_id: Some("encoding-fixture".into()),
                        },
                    ))
                    .unwrap();
            },
        );
        result.unwrap();
        let mut state = lease.state.clone();
        state.binding_preparation = Some(crate::turns::routed::BindingPreparation::Pinned {
            version: 1,
            binding_id: "binding_fixture".into(),
            generation: u64::MAX,
        });
        state.retry_not_before_ms = Some(i64::MAX);
        state.deadline_ms = Some(i64::MIN);
        let encoded = serde_json::to_vec(&state).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(bytes(&value).unwrap(), bytes(&state).unwrap());
        let mut restored: TargetState = serde_json::from_slice(&encoded).unwrap();
        restored.version = state.version;
        assert_eq!(restored, state);
    }

    #[tokio::test]
    async fn generic_write_keeps_value_encoding_limits_and_single_serialization() {
        use crate::turns::routed::test_support::{supported, Setup};
        use std::sync::atomic::{AtomicU64, Ordering};
        struct Counted(AtomicU64);
        impl Serialize for Counted {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_u64(self.0.fetch_add(1, Ordering::SeqCst))
            }
        }
        let setup = Setup::new(supported()).await;
        let id = identifier(&"generic-encoding-fixture");
        let owner = &setup.plan.identity.owner;
        let retained = setup.plan.retained_until;
        assert_eq!(
            setup
                .journal()
                .write(&id, owner, retained, &u128::MAX, None)
                .await,
            Err(ExecutionError::Invalid)
        );
        assert_eq!(
            setup
                .journal()
                .write(&id, owner, retained, &u128::MAX, Some(u64::MAX))
                .await,
            Err(ExecutionError::Corrupt)
        );
        let counted = Counted(AtomicU64::new(17));
        setup.server.fault(id.clone(), true, false);
        assert_eq!(
            setup
                .journal()
                .write(&id, owner, retained, &counted, None)
                .await
                .unwrap(),
            1
        );
        assert_eq!(counted.0.load(Ordering::SeqCst), 18);
        assert_eq!(
            setup.journal().read::<u64>(&id).await.unwrap(),
            Some((17, 1))
        );
    }
}
