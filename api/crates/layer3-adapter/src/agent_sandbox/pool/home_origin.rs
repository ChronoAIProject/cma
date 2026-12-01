use super::{rejected, NativePoolClaim, Result};
use crate::HomeVolumeRequest;
use serde::{Deserialize, Serialize};

/// Physical identities frozen on the Claim and Sandbox before runtime admission.
/// Legacy adoption also records this on the detached PVC; native VCT homes keep
/// the controller owner chain and persist this authority in the home receipt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolHomeOrigin {
    pub claim: NativePoolClaim,
    pub sandbox_uid: String,
    pub pvc_uid: String,
}

impl NativePoolHomeOrigin {
    pub fn validate_for(
        &self,
        namespace: &str,
        controller: &str,
        request: &HomeVolumeRequest,
    ) -> Result<()> {
        self.claim.request.validate()?;
        let pool = &self.claim.request.pool;
        let config_sha256 =
            super::model::policy_digest(namespace, controller, &pool.pod_policy, &pool.spec)?;
        let claim_name = claim_name(
            controller,
            &request.sandbox_id,
            self.claim.request.runtime_generation,
        )?;
        if &self.claim.request.home != request
            || pool.config_sha256 != config_sha256
            || self.claim.name != claim_name
            || self.claim.resource_version.is_empty()
            || [&self.claim.uid, &self.sandbox_uid, &self.pvc_uid]
                .into_iter()
                .any(|v| !super::super::model::dns_label(v))
            || pool.name != format!("cma-pool-{}", &pool.config_sha256[..48])
            || pool.template_name != format!("cma-template-{}", &pool.config_sha256[..48])
        {
            return Err(rejected("native home origin does not match its allocation"));
        }
        self.storage_reference()?;
        Ok(())
    }

    pub fn storage_reference(&self) -> Result<String> {
        let name = self
            .claim
            .sandbox_name
            .as_deref()
            .filter(|name| super::super::model::dns_label(name))
            .ok_or_else(|| rejected("native home has no assigned Sandbox"))?;
        Ok(format!("home-{name}"))
    }
}

pub(super) fn claim_name(controller: &str, sandbox_id: &str, generation: u64) -> Result<String> {
    let digest = crate::provider_request_digest(&(controller, sandbox_id, generation))?;
    Ok(format!("cma-claim-{}", &digest[..48]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_claim_key_preserves_historical_name_and_generation() {
        use super::super::super::model::{allocation_sandbox_id, dns_label};

        let sandbox_id = allocation_sandbox_id("sbx-sbx_one", "sbx_one").unwrap();
        let name = claim_name("fixture", sandbox_id, 1).unwrap();
        assert!(dns_label(&name));
        assert_eq!(name, claim_name("fixture", "sbx_one", 1).unwrap());
        assert_ne!(name, claim_name("fixture", sandbox_id, 2).unwrap());
        assert!(allocation_sandbox_id("sbx-sbx_other", "sbx_one").is_err());
    }
}
