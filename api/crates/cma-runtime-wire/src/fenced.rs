//! Authority envelopes for runtime mutations.

#[allow(unused_imports)]
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("fenced_spec.rs");

/// A runtime mutation paired with the caller's monotonic lifecycle authority.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct FencedRequest<T, P, A> {
    pub authority_fence: u64,
    pub request: T,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default = "Option::default", skip_serializing_if = "Option::is_none")
    )]
    pub provenance: Option<P>,
    /// Transport-only consent tool material for numbered Agent Open and Restart.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default = "Option::default", skip_serializing_if = "Option::is_none")
    )]
    pub startup_access_tool: Option<A>,
}

/// A mutation receipt acknowledging the exact authority fence that executed it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct FencedReceipt<T, S> {
    pub authority_fence: u64,
    pub receipt: T,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default = "Option::default", skip_serializing_if = "Option::is_none")
    )]
    pub runtime_status: Option<S>,
}

/// Identity borrowed from the request through its authority envelope.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RequestIdentity<'a, T> {
    fence: u64,
    payload: &'a T,
}

/// Evidence borrowed from the received authority envelope.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReplyEvidence<'a, T> {
    fence: u64,
    payload: &'a T,
}

impl<T, P, A> FencedRequest<T, P, A> {
    // formal: no decision — Construct a transport envelope with no provenance or consent material.
    pub fn new(authority_fence: u64, request: T) -> Self {
        Self {
            authority_fence,
            request,
            provenance: None,
            startup_access_tool: None,
        }
    }

    // formal: no decision — Construct a transport envelope carrying the supplied provenance and no consent material.
    pub fn new_v4(authority_fence: u64, request: T, provenance: P) -> Self {
        Self {
            authority_fence,
            request,
            provenance: Some(provenance),
            startup_access_tool: None,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl<T, P, A> FencedRequest<T, P, A> {
    // Projection — Read the expected fence and immutable payload from this request.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_identity(result, self)))]
    pub fn request_identity(&self) -> RequestIdentity<'_, T> {
        RequestIdentity {
            fence: self.authority_fence,
            payload: &self.request,
        }
    }
}

impl<T, S> FencedReceipt<T, S> {
    // formal: no decision — Construct a transport receipt with the supplied authority and payload and no runtime status.
    pub fn new(authority_fence: u64, receipt: T) -> Self {
        Self {
            authority_fence,
            receipt,
            runtime_status: None,
        }
    }

    // formal: no decision — Attach the supplied runtime status while preserving the authority and payload.
    pub fn with_runtime_status(mut self, status: S) -> Self {
        self.runtime_status = Some(status);
        self
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl<T, S> FencedReceipt<T, S> {
    // Projection — Read the observed fence and receipt payload from this received envelope.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reply_evidence(result, self)))]
    pub fn reply_evidence(&self) -> ReplyEvidence<'_, T> {
        ReplyEvidence {
            fence: self.authority_fence,
            payload: &self.receipt,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl<'a, T> RequestIdentity<'a, T> {
    // Projection — Read the exact request authority and immutable request payload.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_parts(self, result)))]
    pub fn parts(&self) -> (u64, &'a T) {
        (self.fence, self.payload)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl<'a, T> ReplyEvidence<'a, T> {
    // Projection — Read the exact observed authority and received receipt payload.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reply_parts(self, result)))]
    pub fn parts(&self) -> (u64, &'a T) {
        (self.fence, self.payload)
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl<T: serde::Serialize, P: serde::Serialize, A: serde::Serialize> serde::Serialize for FencedRequest<T, P, A> { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de, T: serde::Deserialize<'de>, P: serde::Deserialize<'de>, A: serde::Deserialize<'de>> serde::Deserialize<'de> for FencedRequest<T, P, A> { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<T: serde::Serialize, S: serde::Serialize> serde::Serialize for FencedReceipt<T, S> { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de, T: serde::Deserialize<'de>, S: serde::Deserialize<'de>> serde::Deserialize<'de> for FencedReceipt<T, S> { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
