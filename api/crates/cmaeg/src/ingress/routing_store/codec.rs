use super::types::*;
use cmaeg_core::{profile::canonical_json, seal::MAX_BLOB_BYTES};
use ring::digest::{digest, Context, SHA256};
use serde::{de::DeserializeOwned, Serialize};

pub(super) fn hash(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = digest(&SHA256, bytes);
    let mut encoded = String::with_capacity(64);
    for byte in digest.as_ref() {
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 15)]));
    }
    encoded
}
pub(super) fn is_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|v| v.is_ascii_digit() || (b'a'..=b'f').contains(&v))
}
pub(super) fn canonical(value: &impl Serialize) -> Result<Vec<u8>, AdmissionError> {
    let value = serde_json::to_value(value).map_err(|_| AdmissionError::Invalid)?;
    Ok(canonical_json(value).into_bytes())
}
pub(super) fn identifier(domain: &str, value: &impl Serialize) -> String {
    let mut sha = Context::new(&SHA256);
    sha.update(domain.as_bytes());
    sha.update(&[0]);
    sha.update(&canonical(value).expect("routing identifiers serialize"));
    let mut bytes: [u8; 16] = sha.finish().as_ref()[..16].try_into().unwrap();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(bytes).to_string()
}

pub(super) fn request_hash(
    activity: &cmaeg_core::activity::Activity,
    raw: &[u8],
) -> Result<String, AdmissionError> {
    let mut activity = serde_json::to_value(activity).map_err(|_| AdmissionError::Invalid)?;
    // Routing and fallback ingress wall-clock time are not logical request data.
    // Explicit producer time remains inside the preserved raw event/CloudEvent.
    let object = activity.as_object_mut().ok_or(AdmissionError::Invalid)?;
    object.remove("routing");
    object.remove("occurred_at");
    let source = match serde_json::from_slice::<serde_json::Value>(raw) {
        Ok(value) => canonical_json(value).into_bytes(),
        Err(_) => raw.to_vec(),
    };
    let request =
        serde_json::Value::Array(vec![activity, serde_json::Value::String(hash(&source))]);
    Ok(hash(canonical_json(request).as_bytes()))
}

pub(super) fn encode(value: &Manifest) -> Result<Vec<u8>, AdmissionError> {
    encode_bounded(value)
}

fn encode_bounded(value: &impl Serialize) -> Result<Vec<u8>, AdmissionError> {
    let bytes = canonical(value)?;
    if bytes.len() > MAX_BLOB_BYTES {
        return Err(AdmissionError::TooLarge);
    }
    Ok(bytes)
}
pub(super) fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, AdmissionError> {
    serde_json::from_slice(bytes).map_err(|_| AdmissionError::Corrupt)
}

pub(super) fn chunk_bytes(
    manifest: &Manifest,
    index: usize,
    bytes: &[u8],
) -> Result<Vec<u8>, AdmissionError> {
    encode_bounded(&Chunk {
        kind: CHUNK_KIND.into(),
        root: manifest.id.clone(),
        request_hash: manifest.request_hash.clone(),
        payload_hash: manifest.payload_hash.clone(),
        index,
        count: manifest.chunk_hashes.len(),
        retained_until: manifest.retained_until,
        bytes: bytes.to_vec(),
    })
}
pub(super) fn open_chunk(
    manifest: &Manifest,
    index: usize,
    bytes: &[u8],
) -> Result<Vec<u8>, AdmissionError> {
    let chunk: Chunk = decode(bytes)?;
    let expected_len = (manifest.payload_len - index * CHUNK_BYTES).min(CHUNK_BYTES);
    if chunk.kind != CHUNK_KIND
        || chunk.root != manifest.id
        || chunk.request_hash != manifest.request_hash
        || chunk.payload_hash != manifest.payload_hash
        || chunk.index != index
        || chunk.count != manifest.chunk_hashes.len()
        || chunk.retained_until != manifest.retained_until
        || chunk.bytes.len() != expected_len
        || hash(&chunk.bytes) != manifest.chunk_hashes[index]
    {
        return Err(AdmissionError::Corrupt);
    }
    Ok(chunk.bytes)
}

pub(super) mod base64_bytes {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use serde::{de::Error, Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        STANDARD
            .decode(String::deserialize(deserializer)?)
            .map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn hashes_and_identifiers_preserve_retained_record_bytes() {
        assert_eq!(
            hash(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        for len in [0, 1, 55, 56, 63, 64, 65, CHUNK_BYTES, MAX_PAYLOAD_BYTES] {
            let input: Vec<_> = (0..len).map(|i| (i % 251) as u8).collect();
            assert_eq!(
                hash(&input),
                format!("{:x}", Sha256::digest(&input)),
                "{len}"
            );
        }
        let value = serde_json::json!({"z":[{"b":2,"a":"界"},null,true],"a":1});
        for domain in ["", "routed-plan-v1", "routed-target-v1", "routing\0suffix"] {
            let mut reference = Sha256::new();
            reference.update(domain.as_bytes());
            reference.update([0]);
            reference.update(canonical(&value).unwrap());
            let mut bytes: [u8; 16] = reference.finalize()[..16].try_into().unwrap();
            bytes[6] = (bytes[6] & 0x0f) | 0x40;
            bytes[8] = (bytes[8] & 0x3f) | 0x80;
            assert_eq!(
                identifier(domain, &value),
                uuid::Uuid::from_bytes(bytes).to_string()
            );
        }
        assert_ne!(
            identifier("routed-plan-v1", &value),
            identifier("routed-target-v1", &value)
        );
    }
}
