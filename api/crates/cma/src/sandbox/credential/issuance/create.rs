use super::*;

impl ManagedSandboxCredentials {
    pub(crate) async fn issue_for_create(
        &self,
        custody: &MongoSandboxCredentialStore,
        sandbox: &Sandbox,
        operation: &OperationContext,
        now: SystemTime,
    ) -> Result<CredentialMaterial, CredentialError> {
        if !issuance_operation_allowed(
            operation.sandbox_id.as_str(),
            sandbox.id.as_str(),
            matches!(
                operation.lease.op_kind,
                MajorOpKind::ClaimPreparedSandbox | MajorOpKind::ProvisionSandbox
            ),
            operation.lease.phase == OpExecPhase::Executing,
        ) || sandbox.validate().is_err()
        {
            return Err(CredentialError::Security(
                "credential issuance does not match the admitted create".into(),
            ));
        }
        if !sandbox.credential.source.is_managed() {
            let generation = sandbox.credential.key_generation;
            let material = custody
                .get(&sandbox.id, generation)
                .await
                .map_err(custody_error)?
                .ok_or(CredentialError::Uncertain)?;
            return owned_material(material, sandbox);
        }
        if !issuance_generation_allowed(
            sandbox.credential.pending.is_some(),
            sandbox.credential.next_generation(),
            1,
        ) {
            return Err(CredentialError::Uncertain);
        }
        self.issue_with_grant(
            sandbox,
            1,
            now,
            IssuanceGrant::Admitted {
                custody,
                fence: CredentialIssuanceFence::Create(operation),
            },
            None,
        )
        .await
    }
}
