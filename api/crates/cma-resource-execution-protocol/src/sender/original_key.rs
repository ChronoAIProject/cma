use super::*;
use sha2::{Digest as _, Sha256};

impl SenderStopRequestV1 {
    /// Derive the stable slot for this registration and closing watermark.
    /// The full request and authenticated sender must still match before use.
    pub fn original_key(&self) -> ProtocolResult<Digest> {
        let watermark = self.closing_watermark()?;
        let mut hash = Sha256::new();
        hash.update(b"cmaeg.sender-stop.key\0\x01");
        update_digest(&mut hash, &self.channel.issuer)?;
        update_digest(&mut hash, &self.registration)?;
        match &self.closing {
            SenderClosingV1::Channel { authority, .. } => {
                hash.update([1]);
                update_digest(&mut hash, &authority.issuer)?;
                update_digest(&mut hash, &authority.record_incarnation)?;
                hash.update([match authority.owner_kind {
                    ChannelOwnerKindV1::Person => 1,
                    ChannelOwnerKindV1::Organization => 2,
                }]);
                update_digest(&mut hash, &authority.owner_subject)?;
                hash.update(authority.generation.get().to_be_bytes());
            }
            SenderClosingV1::Share { revocation } => {
                hash.update([2]);
                update_digest(&mut hash, &revocation.family.origin)?;
                let id = revocation.family.share_id.as_str().as_bytes();
                let length = u32::try_from(id.len()).map_err(|_| ProtocolError::InvalidIdentity)?;
                hash.update(length.to_be_bytes());
                hash.update(id);
                hash.update(revocation.family.generation.get().to_be_bytes());
            }
        }
        hash.update(watermark.get().to_be_bytes());
        Digest::new(&format!("{:x}", hash.finalize()))
    }
}

fn update_digest(hash: &mut Sha256, digest: &Digest) -> ProtocolResult<()> {
    let mut bytes = [0_u8; 32];
    for (byte, hex) in bytes
        .iter_mut()
        .zip(digest.as_str().as_bytes().chunks_exact(2))
    {
        let hex = std::str::from_utf8(hex).map_err(|_| ProtocolError::InvalidIdentity)?;
        *byte = u8::from_str_radix(hex, 16).map_err(|_| ProtocolError::InvalidIdentity)?;
    }
    hash.update(bytes);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keys_match_channel_and_share_canonical_vectors() {
        let issuer = "11".repeat(32);
        let channel = json!({
            "issuer": issuer, "record_incarnation": "33".repeat(32),
            "owner_kind": "person", "owner_subject": "44".repeat(32), "generation": 3,
        });
        let family = json!({"origin": "55".repeat(32), "share_id": "share:甲", "generation": 3});
        let operation_id = "66".repeat(32);
        let grant = json!({
            "family": family, "share_revision": 2, "policy_revision": 3,
            "target_ancestry": operation_id, "capability": "operate_agent", "actor": operation_id,
        });
        for (closing, basis, expected) in [
            (
                json!({"kind":"channel", "operation_id":operation_id, "authority":channel, "watermark":8}),
                json!({"kind":"owner"}),
                "19ecf9fe42c5326e00539ea5ae4ac9f723dbda2eb434421298ff626bfcb58fb3",
            ),
            (
                json!({"kind":"share","revocation":{"operation_id":operation_id,"family":family,"watermark":8}}),
                json!({"kind":"share","grant":grant}),
                "da2d7456ef197783b94c0936b313a82219b1d1fede522b823c54c26ffa228c3a",
            ),
        ] {
            let request: SenderStopRequestV1 = serde_json::from_value(json!({
                "protocol":1, "registration":"22".repeat(32),
                "sender":{"instance":"gateway","incarnation":operation_id,"boot":"first"},
                "closing":closing, "channel":channel, "basis":basis,
                "source_consumer":operation_id, "custody":operation_id, "origin":operation_id,
                "credential_config":operation_id, "target":operation_id, "effect_id":"effect",
                "request_digest":operation_id,
            }))
            .unwrap();
            assert_eq!(request.original_key().unwrap().as_str(), expected);
            let mut stale = request.clone();
            stale.sender.boot = OpaqueId::new("second").unwrap();
            assert_eq!(
                stale.original_key().unwrap(),
                request.original_key().unwrap()
            );
            assert!(stale.validate_for(&request, &request.sender).is_err());

            match &mut stale.closing {
                SenderClosingV1::Channel { authority, .. } => {
                    authority.generation = authority.generation.successor().unwrap();
                }
                SenderClosingV1::Share { revocation } => {
                    revocation.family.generation =
                        revocation.family.generation.successor().unwrap();
                }
            }
            assert_eq!(stale.original_key(), Err(ProtocolError::EvidenceMismatch));
        }
    }
}
