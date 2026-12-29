use super::{
    ChannelOwnerKindV1, Digest, Generation, ProtocolError, ProtocolResult, SenderBasisV1,
    SenderClosingV1, SenderStopRequestV1,
};
use sha2::{Digest as _, Sha256};

// The original streaming writer and closing checks serve as the parity oracle.
pub(super) fn serialize(domain: &[u8], request: &SenderStopRequestV1) -> ProtocolResult<Digest> {
    let watermark = closing_watermark(request)?;
    let mut hash = Sha256::new();
    hash.update(domain);
    update_digest(&mut hash, &request.channel.issuer)?;
    update_digest(&mut hash, &request.registration)?;
    match &request.closing {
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

pub(super) fn closing_watermark(request: &SenderStopRequestV1) -> ProtocolResult<Generation> {
    if request.protocol != 1 {
        return Err(ProtocolError::Unsupported);
    }
    if matches!(&request.basis, SenderBasisV1::Share { grant }
        if grant.share_revision > grant.policy_revision)
    {
        return Err(ProtocolError::InvalidIdentity);
    }
    match (&request.closing, &request.basis) {
        (
            SenderClosingV1::Channel {
                authority,
                watermark,
                ..
            },
            _,
        ) if authority == &request.channel => Ok(*watermark),
        (SenderClosingV1::Share { revocation }, SenderBasisV1::Share { grant })
            if revocation.family == grant.family =>
        {
            Ok(revocation.watermark)
        }
        _ => Err(ProtocolError::EvidenceMismatch),
    }
}
