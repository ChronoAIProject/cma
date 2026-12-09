use super::{interaction, MasterKeyRing, OpenError, SealError, TokenKind};
use serde::{Deserialize, Serialize};

const MAX_EVIDENCE_BYTES: usize = 32 * 1024;
const MAX_EVIDENCE_WIRE_BYTES: usize = 14 + (MAX_EVIDENCE_BYTES + 28).div_ceil(3) * 4;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SenderStopStage {
    Requested,
    BarrierRecorded,
    ReceiptRecorded,
}

impl SenderStopStage {
    pub const fn revision(self) -> i64 {
        match self {
            Self::Requested => 1,
            Self::BarrierRecorded => 2,
            Self::ReceiptRecorded => 3,
        }
    }

    pub const fn stored_name(self) -> &'static str {
        match self {
            Self::Requested => "requested",
            Self::BarrierRecorded => "barrier_recorded",
            Self::ReceiptRecorded => "receipt_recorded",
        }
    }
}

fn context(key: &str, stage: SenderStopStage, revision: i64) -> Option<String> {
    if !valid_key(key) || revision != stage.revision() {
        return None;
    }
    let stage = match stage {
        SenderStopStage::Requested => "requested",
        SenderStopStage::BarrierRecorded => "barrier",
        SenderStopStage::ReceiptRecorded => "receipt",
    };
    Some(format!(":{key}:1:{stage}:{revision}"))
}

pub fn valid_key(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub fn seal(
    keys: &MasterKeyRing,
    key: &str,
    stage: SenderStopStage,
    plaintext: &[u8],
) -> Result<Vec<u8>, SealError> {
    if plaintext.len() > MAX_EVIDENCE_BYTES {
        return Err(SealError::TooLarge);
    }
    let context = context(key, stage, stage.revision()).ok_or(SealError::InvalidPayload)?;
    interaction::seal_bound_blob(keys, TokenKind::SenderStop, &context, plaintext)
}

pub fn open(
    keys: &MasterKeyRing,
    key: &str,
    stage: SenderStopStage,
    revision: i64,
    ciphertext: &[u8],
) -> Result<Vec<u8>, OpenError> {
    if ciphertext.len() > MAX_EVIDENCE_WIRE_BYTES {
        return Err(OpenError::Format);
    }
    let context = context(key, stage, revision).ok_or(OpenError::Format)?;
    let plaintext =
        interaction::open_bound_blob(keys, TokenKind::SenderStop, &context, ciphertext)?.payload;
    if plaintext.len() > MAX_EVIDENCE_BYTES {
        return Err(OpenError::Format);
    }
    Ok(plaintext)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};

    #[test]
    fn evidence_is_bound_to_its_slot_stage_and_revision() {
        let keys = MasterKeyRing::parse(&format!("3:{}", STANDARD.encode([5_u8; 32]))).unwrap();
        let key = "1".repeat(64);
        let evidence = vec![5; MAX_EVIDENCE_BYTES];
        let stage = SenderStopStage::BarrierRecorded;
        let token = seal(&keys, &key, stage, &evidence).unwrap();
        assert_eq!(open(&keys, &key, stage, 2, &token).unwrap(), evidence);
        assert!(open(&keys, &"2".repeat(64), stage, 2, &token).is_err());
        assert!(open(&keys, &key, stage, 1, &token).is_err());
        assert!(open(&keys, &key, SenderStopStage::Requested, 1, &token).is_err());
        assert!(super::super::open_blob(&keys, &token).is_err());
        let old = super::super::seal_blob(&keys, &evidence).unwrap();
        assert!(open(&keys, &key, stage, 2, &old).is_err());
        assert!(matches!(
            seal(&keys, &key, stage, &vec![0; MAX_EVIDENCE_BYTES + 1]),
            Err(SealError::TooLarge)
        ));
    }
}
