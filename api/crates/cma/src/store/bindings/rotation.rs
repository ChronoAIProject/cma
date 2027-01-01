#[cfg(test)]
mod tests {
    use super::super::mongo_tests::{binding, fixture, NOW};
    use super::super::*;
    use crate::sandbox::ManagedSandboxCredentials;
    use crate::sandbox::SandboxCredentialCustody;
    use crate::store::{AuthEncryptionKey, MongoSandboxCredentialStore};
    use base64::Engine;
    use cma_core_store::binding_custody::stored_generation;
    use layer2_core::sandbox::binding::ProvidedCredential;
    use layer2_core::sandbox::binding::{BindingCredentialCustody, BindingState, BindingWork};
    use layer2_core::sandbox::store::SandboxStore;
    use layer2_core::sandbox::SandboxStatus;
    use layer2_core::sandbox::{
        RuntimeBinding, SandboxHome, SandboxHomeRecovery, SandboxWorkState,
    };
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};
    use std::sync::Arc;

    fn runtime_generation(document: &Document) -> Option<u64> {
        stored_generation(document).and_then(|value| u64::try_from(value).ok())
    }

    #[test]
    fn binding_rotation_requires_a_scalar_runtime_generation() {
        assert_eq!(
            runtime_generation(&doc! {"runtime_generation": 0}).unwrap(),
            0
        );
        assert_eq!(
            runtime_generation(&doc! {"runtime_generation": 7_i64}).unwrap(),
            7
        );
        for document in [
            doc! {},
            doc! {"runtime_generation": -1_i64},
            doc! {"runtime_generation": [7_i64]},
            doc! {"runtime_generation": 7.0},
        ] {
            assert!(runtime_generation(&document).is_none());
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn binding_rotation_requires_the_projected_generation_before_retaining_custody() {
        exercise_rotation_authority(SandboxStatus::Active).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn paused_binding_rotation_fences_the_retained_generation() {
        exercise_rotation_authority(SandboxStatus::Paused).await;
    }

    async fn exercise_rotation_authority(status: SandboxStatus) {
        let (client, database, store) = fixture().await;
        let encryption = AuthEncryptionKey::from_base64(
            &base64::engine::general_purpose::STANDARD.encode([13; 32]),
        )
        .unwrap();
        let custody = Arc::new(
            MongoSandboxCredentialStore::open(&client, &database, "f3-test", &encryption)
                .await
                .unwrap(),
        );
        let store = Arc::new(store);
        let controller = MongoBindingCredentials::new(store.clone(), custody.clone());
        let original = ProvidedCredential::new(format!("nyx_{}", "a".repeat(32))).unwrap();
        let replacement = ProvidedCredential::new(format!("nyx_{}", "b".repeat(32))).unwrap();
        let mut binding = binding();
        binding.key_sha256 = original.sha256();
        store.save_binding(None, binding.clone()).await.unwrap();
        controller
            .retain_binding(&binding, &original)
            .await
            .unwrap();
        binding.state = BindingState::Ready;
        binding.work = BindingWork::Idle;
        binding.advance_revision(NOW.into()).unwrap();
        store.save_binding(Some(1), binding.clone()).await.unwrap();

        let mut sandbox = super::super::admission_tests::sandbox(&binding);
        sandbox.status = status;
        sandbox.lifecycle.runtime_generation_high_water = 2;
        let (expected_generation, different_generation) = if status == SandboxStatus::Active {
            sandbox.runtime = Some(RuntimeBinding {
                boot_id: None,
                runtime_id: "fixture-runtime".into(),
                runtime_version: "fixture-version".into(),
                provision_generation: Some(1),
                bound_at: NOW.into(),
            });
            (1_i64, 2_i64)
        } else {
            let mut home = SandboxHome::reserve(
                &sandbox.id,
                HomeVolumePolicy {
                    mode: Default::default(),
                    storage_class: "fixture-storage".into(),
                    capacity_gib: 8,
                    template_name: "fixture-home".into(),
                    template_generation: "fixture-generation".into(),
                },
            )
            .unwrap();
            home.bind(HomeVolumeReceipt {
                volume_id: home.request.volume_id.clone(),
                request_sha256: home.request.computed_sha256(),
                storage_reference: "fixture-home".into(),
                storage_generation: "fixture-storage-generation".into(),
                native_authority: None,
            })
            .unwrap();
            let home_identity = home.attachment().unwrap().identity().unwrap();
            sandbox.lifecycle.home = Some(Box::new(home));
            sandbox.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
                home_identity,
                source_generation: 2,
                resume_pause: None,
            }));
            (2_i64, 1_i64)
        };
        sandbox.work = SandboxWorkState::settled(NOW.into());
        sandbox.credential.current = Some(
            ManagedSandboxCredentials::binding_material(&binding, &original)
                .unwrap()
                .authority,
        );
        sandbox.credential.key_generation = 1;
        sandbox.credential.delivered = true;
        store.create_sandbox(sandbox.clone()).await.unwrap();
        let retained_custody = custody.get(&sandbox.id, 1).await.unwrap().unwrap();
        let filter = doc! {"_id": sandbox.id.as_str()};
        let binding_filter = doc! {"_id": &binding.binding_id};
        let original_binding = store
            .bindings
            .records
            .find_one(binding_filter.clone())
            .await
            .unwrap()
            .unwrap();
        for projection in [
            doc! {"$unset": {"runtime_generation": ""}},
            doc! {"$set": {"runtime_generation": [1_i64]}},
            doc! {"$set": {"runtime_generation": different_generation}},
        ] {
            store
                .sandboxes
                .update_one(filter.clone(), projection)
                .await
                .unwrap();
            let sandbox_before = store.sandboxes.find_one(filter.clone()).await.unwrap();
            assert!(controller
                .rotate_binding(&binding, &replacement)
                .await
                .is_err());
            let old_custody = custody.get(&sandbox.id, 1).await.unwrap().unwrap();
            assert_eq!(old_custody.authority, retained_custody.authority);
            assert!(old_custody.value.expose() == retained_custody.value.expose());
            assert!(custody.get(&sandbox.id, 2).await.unwrap().is_none());
            assert_eq!(
                store
                    .bindings
                    .records
                    .find_one(binding_filter.clone())
                    .await
                    .unwrap()
                    .as_ref(),
                Some(&original_binding)
            );
            assert_eq!(
                store.sandboxes.find_one(filter.clone()).await.unwrap(),
                sandbox_before
            );
        }

        store
            .sandboxes
            .update_one(
                filter,
                doc! {"$set": {"runtime_generation": expected_generation}},
            )
            .await
            .unwrap();
        let rotated = controller
            .rotate_binding(&binding, &replacement)
            .await
            .unwrap();
        assert_eq!(rotated.work, BindingWork::DeliverCredential);
        let stored = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
        assert_eq!(stored.status, status);
        assert_eq!(stored.runtime, sandbox.runtime);
        assert_eq!(stored.work, sandbox.work);
        let replacement_custody = custody.get(&sandbox.id, 2).await.unwrap().unwrap();
        assert!(replacement_custody.value.expose() == replacement.expose());
        if status == SandboxStatus::Active {
            assert_eq!(stored.credential.current, sandbox.credential.current);
            assert_eq!(
                stored.credential.pending.as_ref(),
                Some(&replacement_custody.authority)
            );
        } else {
            assert_eq!(
                stored.credential.current.as_ref(),
                Some(&replacement_custody.authority)
            );
            assert!(stored.credential.pending.is_none());
        }
        client.database(&database).drop().await.unwrap();
    }
}
