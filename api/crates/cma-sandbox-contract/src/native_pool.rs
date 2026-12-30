//! Persisted identity of the Claim and the members observed before cleanup.
use cma_runtime_wire::agent_sandbox::{model::dns_label, pool::claim::NativePoolClaim};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolMember {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pvc_uid: Option<String>,
    pub name: String,
    pub uid: String,
}

impl NativePoolMember {
    pub fn new(name: String, identity: String, storage_identity: Option<String>) -> Self {
        Self {
            pvc_uid: storage_identity,
            name,
            uid: identity,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolCleanup<Request> {
    pub request: Request,
    pub claim: Option<NativePoolClaim<Request>>,
    pub members: Vec<NativePoolMember>,
}

/// The provider validates its own request and constructs its public rejection.
pub trait CleanupRequest: Eq {
    type Error;
    fn validate_request(&self) -> Result<(), Self::Error>;
    fn rejected(detail: &'static str) -> Self::Error;
}

impl<Request: CleanupRequest> NativePoolCleanup<Request> {
    pub fn validate(&self) -> Result<(), Request::Error> {
        self.request.validate_request()?;
        if self
            .claim
            .as_ref()
            .is_some_and(|claim| claim.request != self.request)
            || (self.claim.is_none() && !self.members.is_empty())
            || self.members.len() > 16
            || self.members.iter().any(|member| {
                !dns_label(&member.name)
                    || !dns_label(&member.uid)
                    || member
                        .pvc_uid
                        .as_ref()
                        .is_some_and(|v| !dns_label(v))
            })
        {
            return Err(Request::rejected("native cleanup authority is invalid"));
        }
        let names: std::collections::BTreeSet<_> = self.members.iter().map(|m| &m.name).collect();
        if names.len() != self.members.len() {
            return Err(Request::rejected("native cleanup repeats a member name"));
        }
        Ok(())
    }
}
