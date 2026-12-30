use layer3_adapter::agent_sandbox::NativePoolClaimRequest;

pub type SandboxHome = cma_sandbox_domain::home::SandboxHome<NativePoolClaimRequest>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SandboxId;
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

    #[test]
    fn reservation_survives_restart_and_cannot_bind_replacement_storage() {
        let id = SandboxId("sandbox-home".into());
        let mut home = SandboxHome::reserve(
            &id,
            HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "storage".into(),
                capacity_gib: 64,
                template_name: "empty".into(),
                template_generation: "seed-generation".into(),
            },
        )
        .unwrap();
        let receipt = HomeVolumeReceipt {
            native_authority: None,
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "home-volume".into(),
            storage_generation: "original".into(),
        };
        home.bind(receipt.clone()).unwrap();
        let encoded = serde_json::to_vec(&home).unwrap();
        let mut reopened: SandboxHome = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(reopened, home);
        reopened.bind(receipt.clone()).unwrap();
        let mut replacement = receipt.clone();
        replacement.storage_generation = "reused-name".into();
        assert!(reopened.bind(replacement).is_err());
        assert!(reopened
            .validate(&SandboxId("other-sandbox".into()))
            .is_err());
        reopened.released = true;
        assert!(reopened.attachment().is_none());
        assert!(reopened.bind(receipt).is_err());
    }
}
