use super::{
    conflict, ApplyError, Document, LifecycleAdmission, MajorOpKind, MongoSandboxStore, Sandbox,
    SandboxStoreError,
};
use layer2_core::{sandbox::lifecycle::ActiveOpLease, sandbox_shard_id, DeterministicKeyTree};

impl MongoSandboxStore {
    pub(super) async fn command_successor(
        &self,
        row: &Document,
        expected: &Sandbox,
        kind: MajorOpKind,
        authority: LifecycleAdmission<'_, '_>,
    ) -> Result<ActiveOpLease, ApplyError> {
        let shard = sandbox_shard_id(expected.id.as_str());
        let unavailable = || {
            ApplyError::Domain(SandboxStoreError::Unavailable(
                "Sandbox lifecycle placement is unavailable".into(),
            ))
        };
        let view = self
            .sandbox_admission_routing()
            .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
            .ok_or_else(unavailable)?;
        let member = view
            .owner_of(shard)
            .map(|member| member.instance_id.as_str())
            .ok_or_else(unavailable)?;
        if let LifecycleAdmission::LostRevive(startup) = authority {
            if view.placement_revision() != startup.placement_revision
                || startup.member_instance_id != member
                || !startup.buckets.contains(&shard)
            {
                return Err(conflict());
            }
        }
        let operation_id = match authority {
            LifecycleAdmission::Financial(id) => id.to_owned(),
            LifecycleAdmission::DurableControl(record) => record.envelope.command_id.to_string(),
            LifecycleAdmission::LostRevive(_) => expected
                .runtime_loss_operation_id(expected.revision.checked_add(1).ok_or_else(conflict)?),
            LifecycleAdmission::Command => {
                DeterministicKeyTree::new(expected.id.as_str(), "lifecycle", expected.revision)
                    .supervisor_operation_key(match kind {
                        MajorOpKind::PauseSandbox => "pause.admit",
                        _ => "revive.admit",
                    })
                    .to_string()
            }
        };
        self.retained_successor(row, kind, &operation_id, member, None)
            .await
    }
}
