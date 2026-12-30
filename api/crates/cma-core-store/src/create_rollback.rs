//! Retained values read and written by the Sandbox Create rollback transaction.

use layer2_core::sandbox::{agent_io::AdmissionReceipt, lifecycle::ActiveOpLease, Agent, Sandbox};
use layer3_adapter::{agent_sandbox::NativePoolCleanup, HomeVolumeAttachment, HomeVolumeReceipt};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize)]
pub struct CreateStartup {
    pub agent: Agent,
    pub lease: ActiveOpLease,
    pub receipt: Option<AdmissionReceipt>,
    pub hold: Option<String>,
}

#[derive(Clone)]
pub enum RollbackHome {
    Observed(Box<HomeVolumeReceipt>),
    Outstanding,
}

#[derive(Clone)]
pub struct CreateRollbackReceipt {
    pub parent: Sandbox,
    pub startup: Option<CreateStartup>,
    pub observed_home: Option<RollbackHome>,
    pub detached_home: Option<DetachedHomeAuthority>,
    pub claim_cleanup: Option<NativePoolCleanup>,
}

/// Detached native runtime and storage authority returned by `claim_and_adopt_once`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetachedHomeAuthority {
    pub claim_name: String,
    pub claim_uid: String,
    pub sandbox_name: String,
    pub sandbox_uid: String,
    pub pvc_name: String,
    pub pvc_uid: String,
    pub pool_id: String,
    pub image: String,
    pub home_attachment: HomeVolumeAttachment,
    pub home_receipt: HomeVolumeReceipt,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompactHomeReceipt {
    volume_id: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum HomeReceiptWireOwned {
    Full(HomeVolumeReceipt),
    Compact(CompactHomeReceipt),
}

#[derive(Serialize)]
struct DetachedHomeAuthorityWireRef<'a> {
    claim_name: &'a str,
    claim_uid: &'a str,
    sandbox_name: &'a str,
    sandbox_uid: &'a str,
    pvc_name: &'a str,
    pvc_uid: &'a str,
    pool_id: &'a str,
    image: &'a str,
    home_attachment: &'a HomeVolumeAttachment,
    home_receipt: &'a HomeVolumeReceipt,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DetachedHomeAuthorityWireOwned {
    claim_name: String,
    claim_uid: String,
    sandbox_name: String,
    sandbox_uid: String,
    pvc_name: String,
    pvc_uid: String,
    pool_id: String,
    image: String,
    home_attachment: HomeVolumeAttachment,
    home_receipt: HomeReceiptWireOwned,
}

impl Serialize for DetachedHomeAuthority {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DetachedHomeAuthorityWireRef {
            claim_name: &self.claim_name,
            claim_uid: &self.claim_uid,
            sandbox_name: &self.sandbox_name,
            sandbox_uid: &self.sandbox_uid,
            pvc_name: &self.pvc_name,
            pvc_uid: &self.pvc_uid,
            pool_id: &self.pool_id,
            image: &self.image,
            home_attachment: &self.home_attachment,
            home_receipt: &self.home_receipt,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for DetachedHomeAuthority {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = DetachedHomeAuthorityWireOwned::deserialize(deserializer)?;
        let home_receipt = match raw.home_receipt {
            HomeReceiptWireOwned::Full(receipt) => receipt,
            HomeReceiptWireOwned::Compact(compact) => {
                if compact.volume_id != raw.home_attachment.receipt.volume_id {
                    return Err(serde::de::Error::custom(
                        "compact home_receipt volume_id disagrees with home_attachment.receipt",
                    ));
                }
                raw.home_attachment.receipt.clone()
            }
        };
        Ok(Self {
            claim_name: raw.claim_name,
            claim_uid: raw.claim_uid,
            sandbox_name: raw.sandbox_name,
            sandbox_uid: raw.sandbox_uid,
            pvc_name: raw.pvc_name,
            pvc_uid: raw.pvc_uid,
            pool_id: raw.pool_id,
            image: raw.image,
            home_attachment: raw.home_attachment,
            home_receipt,
        })
    }
}
