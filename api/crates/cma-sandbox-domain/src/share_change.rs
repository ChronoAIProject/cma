//! Persisted share change vocabulary used by the share store.

use cma_types::{
    resource_access::{AgentShareAudience, ShareMode},
    SubjectId,
};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum ShareChange {
    Create {
        target_org_id: SubjectId,
        mode: ShareMode,
    },
    CreateLink {
        audience: AgentShareAudience,
        mode: ShareMode,
        token_sha256: String,
    },
    RedeemLink {
        share_id: String,
        token_sha256: String,
        subject: SubjectId,
    },
    SetMode {
        share_id: String,
        mode: ShareMode,
    },
    Revoke {
        share_id: String,
    },
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ShareChange { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ShareChange { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
