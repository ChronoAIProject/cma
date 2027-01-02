use cma_operation_runner::fenced_timeout::create_credential_dispatch::{
    create_credential_dispatch, CreateCredentialAction as Action,
    CreateCredentialObservation as Observation, CreateCredentialSource,
};
use layer2_core::sandbox::SandboxCredentialSource;

use super::*;

impl ManagedSandboxCredentials {
    // formal: blocked — Execute the selected validation, custody read or Create issuance grant. | async credential Store and issuer effects | create_credential_dispatch selects the exact effect, carries its original argument and returns the original result. | sandbox::worker_tests::work_authority_tests::b1_mongo_contracts::create_credential_dispatch::create_credential_admission_preserves_the_saved_custody
    pub(crate) async fn issue_for_create(
        &self,
        custody: &MongoSandboxCredentialStore,
        sandbox: &Sandbox,
        operation: &OperationContext,
        now: SystemTime,
    ) -> Result<CredentialMaterial, CredentialError> {
        let mut observed = Observation::Admission(&sandbox.id, operation);
        loop {
            observed = match create_credential_dispatch(observed) {
                Action::Validate => Observation::Validated(sandbox.validate()),
                Action::ReadSource => {
                    let source = match &sandbox.credential.source {
                        SandboxCredentialSource::Managed => CreateCredentialSource::Managed,
                        SandboxCredentialSource::ManagedConnection { .. } => {
                            CreateCredentialSource::ManagedConnection
                        }
                        SandboxCredentialSource::Provided { .. } => {
                            CreateCredentialSource::Provided
                        }
                        SandboxCredentialSource::Binding { .. } => CreateCredentialSource::Binding,
                    };
                    Observation::Source(source, &sandbox.id, sandbox.credential.key_generation)
                }
                Action::CheckManaged => Observation::Managed(
                    sandbox.credential.pending.as_ref(),
                    sandbox.credential.key_generation,
                    operation,
                    now,
                ),
                Action::ReadSupplied(id, generation) => {
                    Observation::Supplied(custody.get(id, generation).await)
                }
                Action::QualifySupplied(material) => return owned_material(material, sandbox),
                Action::IssueManaged(operation, generation, sampled_at) => {
                    return self
                        .issue_with_grant(
                            sandbox,
                            generation,
                            sampled_at,
                            IssuanceGrant::Admitted {
                                custody,
                                fence: CredentialIssuanceFence::Create(operation),
                            },
                            None,
                        )
                        .await;
                }
                Action::InvalidAdmission => {
                    return Err(CredentialError::Security(
                        "credential issuance does not match the admitted create".into(),
                    ));
                }
                Action::Uncertain => return Err(CredentialError::Uncertain),
                Action::StoreFailure(error) => return Err(custody_error(error)),
            };
        }
    }
}
