//! Wire fixtures for callers testing the complete retained native authority read.
use super::*;
use crate::{
    provider::ProviderSandboxRequest, HomeVolumeAttachment, HomeVolumeReceipt, HomeVolumeRequest,
};
use serde_json::{json, Value};

impl AgentSandboxPools {
    pub fn fixture_native_home(
        &self,
        home: HomeVolumeRequest,
        spec: &NativePoolSpec,
    ) -> Result<HomeVolumeAttachment> {
        let plan = self.plan(spec)?;
        let request = NativePoolClaimRequest {
            pool: NativePoolBinding {
                spec: plan.spec,
                pod_policy: plan.pod_policy,
                name: format!("cma-pool-{}", &plan.config_sha256[..48]),
                uid: "fixture-pool".into(),
                template_name: format!("cma-template-{}", &plan.config_sha256[..48]),
                template_uid: "fixture-template".into(),
                config_sha256: plan.config_sha256,
            },
            home: home.clone(),
            runtime_generation: 1,
        };
        let claim = NativePoolClaim {
            name: model::claim(&self.config, &request)?.name_any(),
            request,
            uid: "claim-uid".into(),
            resource_version: "1".into(),
            sandbox_name: Some("member".into()),
        };
        let origin = NativePoolHomeOrigin::new(claim, "sandbox-uid".into(), "pvc-uid".into());
        let receipt = HomeVolumeReceipt {
            storage_reference: origin.storage_reference()?,
            storage_generation: origin.pvc_uid.clone(),
            native_authority: Some(Box::new(origin)),
            volume_id: home.volume_id.clone(),
            request_sha256: home.computed_sha256(),
        };
        Ok(HomeVolumeAttachment {
            request: home,
            receipt,
        })
    }

    pub fn fixture_native_runtime_objects(
        &self,
        home: &HomeVolumeAttachment,
        request: &ProviderSandboxRequest,
    ) -> Result<(Value, Value, Value)> {
        let origin = home.receipt.native_authority.as_deref().unwrap();
        let name = origin.claim.sandbox_name.as_deref().unwrap();
        let origin_json = serde_json::to_string(origin).unwrap();
        let mut claim = model::claim(&self.config, &origin.claim.request)?;
        claim.metadata.uid = Some(origin.claim.uid.clone());
        claim.metadata.resource_version = Some(origin.claim.resource_version.clone());
        claim
            .metadata
            .annotations
            .get_or_insert_with(Default::default)
            .insert(NATIVE_HOME_ANNOTATION.into(), origin_json);
        claim.data["status"] = json!({"sandbox": {"name": name}});

        let mut member =
            serde_json::to_value(self.runtime_desired_for_home(origin, home, request, name)?)
                .unwrap();
        member["metadata"]["uid"] = json!(origin.sandbox_uid);
        member["metadata"]["resourceVersion"] = json!("7");
        member["metadata"]["generation"] = json!(1);
        member["metadata"]["ownerReferences"] = json!([{
            "apiVersion": API_VERSION, "kind":"SandboxClaim", "controller":true,
            "name":origin.claim.name, "uid":origin.claim.uid
        }]);
        member["status"] = json!({"conditions":[{
            "type":"Ready", "status":"True", "observedGeneration":1
        }]});
        let policy = &home.request.policy;
        let volume = json!({
            "apiVersion": "v1", "kind": "PersistentVolumeClaim",
            "metadata": {
                "name":home.receipt.storage_reference, "namespace":self.config.namespace,
                "uid":origin.pvc_uid, "resourceVersion":"9",
                "labels":{"cma/pool-config":&origin.claim.request.pool.config_sha256[..52]},
                "annotations":{"cma/home-layout":policy.native_layout()},
                "ownerReferences":[{"apiVersion":member["apiVersion"], "kind":"Sandbox",
                    "controller":true, "name":name, "uid":origin.sandbox_uid}]
            },
            "spec":{
                "storageClassName":policy.storage_class, "accessModes":["ReadWriteOncePod"],
                "volumeMode":"Filesystem",
                "resources":{"requests":{"storage":format!("{}Gi",policy.capacity_gib)}}
            }
        });
        Ok((serde_json::to_value(claim).unwrap(), member, volume))
    }
}
