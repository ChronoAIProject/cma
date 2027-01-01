use std::collections::BTreeSet;

use crate::store::sandbox_credentials::custody::retirement_writer_error;
use crate::store::sandbox_credentials::{SANDBOX_CREDENTIALS, SANDBOX_CREDENTIAL_REVOCATIONS};
use cma_auth::auth::keys::valid_provider_key_id;
use cma_core_store::retired_credentials::identity::{
    qualify_retirement_revocation, retirement_material_projection, RetirementMaterial,
};
use layer2_core::sandbox::{RetirementAuthorityVersion, Sandbox};
use mongodb::{bson::doc, ClientSession, Database};

use super::{
    invalid, BTreeMap, CredentialIssuance, CredentialTarget, Document, Origin, RetirementApplyError,
};
use crate::store::outbox_debts::{
    SealedCredentialAuthority, SealedCredentialIssuance, SealedCredentialTargetAuthority,
};

#[derive(Default)]
pub(super) struct OriginalIssuance {
    issuance: Option<SealedCredentialIssuance>,
    issuer: String,
    grant: Option<RetirementAuthorityVersion>,
    issued_keys: BTreeSet<CredentialTarget>,
    issuance_connection: Option<String>,
    connections: BTreeMap<String, String>,
}

impl OriginalIssuance {
    pub(super) fn record(
        &mut self,
        sandbox: &Sandbox,
        issuance: &CredentialIssuance,
        issuer: &str,
        digest: &str,
    ) {
        self.issuance = Some(SealedCredentialIssuance {
            mint_op_id: issuance.operation_id.clone(),
            request_digest: digest.to_owned(),
            generation: issuance.generation,
        });
        self.issuer = issuer.to_owned();
        self.grant = issuance.owner_authority;
        self.issuance_connection = crate::sandbox::issuance_connection_ref(sandbox, issuance);
    }

    pub(super) async fn collect_keys(
        &mut self,
        database: &Database,
        session: &mut ClientSession,
        retire: &Origin,
        keys: &mut BTreeSet<(String, Option<u64>)>,
        prefetched: Option<(Vec<Document>, Vec<Document>)>,
    ) -> Result<(), RetirementApplyError> {
        if let Some((materials, revocations)) = prefetched {
            for row in materials {
                let row: RetirementMaterial =
                    mongodb::bson::deserialize_from_document(row).map_err(invalid)?;
                self.record_material(row, retire, keys)?;
            }
            for row in revocations {
                let key = qualify_retirement_revocation(
                    row,
                    &retire.sandbox_id,
                    &retire.owner_id,
                    valid_provider_key_id,
                )
                .map_err(retirement_writer_error)
                .map_err(super::debt_writer_error)?;
                keys.insert((key, None));
            }
            return Ok(());
        }
        let filter = doc! {"sandbox_id": retire.sandbox_id.as_str()};
        let mut materials = database
            .collection::<RetirementMaterial>(SANDBOX_CREDENTIALS)
            .find(filter.clone())
            .projection(retirement_material_projection())
            .session(&mut *session)
            .await
            .map_err(RetirementApplyError::Driver)?;
        while let Some(row) = materials
            .next(&mut *session)
            .await
            .transpose()
            .map_err(RetirementApplyError::Driver)?
        {
            self.record_material(row, retire, keys)?;
        }
        let mut revocations = database
            .collection::<Document>(SANDBOX_CREDENTIAL_REVOCATIONS)
            .find(filter)
            .session(&mut *session)
            .await
            .map_err(RetirementApplyError::Driver)?;
        while let Some(row) = revocations
            .next(&mut *session)
            .await
            .transpose()
            .map_err(RetirementApplyError::Driver)?
        {
            let key = qualify_retirement_revocation(
                row,
                &retire.sandbox_id,
                &retire.owner_id,
                valid_provider_key_id,
            )
            .map_err(retirement_writer_error)
            .map_err(super::debt_writer_error)?;
            keys.insert((key, None));
        }
        Ok(())
    }

    fn record_material(
        &mut self,
        row: RetirementMaterial,
        retire: &Origin,
        keys: &mut BTreeSet<(String, Option<u64>)>,
    ) -> Result<(), RetirementApplyError> {
        let generation = row
            .qualify(&retire.sandbox_id, &retire.owner_id, valid_provider_key_id)
            .map_err(retirement_writer_error)
            .map_err(super::debt_writer_error)?;
        if self
            .issuance
            .as_ref()
            .is_some_and(|issued| issued.generation == generation)
        {
            if !row.matches_connection(self.issuance_connection.as_deref()) {
                return Err(invalid(
                    "retirement credential connection disagrees with original issuance",
                ));
            }
            if let Some(route) = row.github_route {
                self.connections
                    .insert(row.provider_key_id.clone(), route.service_id);
            }
        }
        keys.insert((row.provider_key_id, Some(generation)));
        Ok(())
    }

    pub(super) fn bind_key(&mut self, target: &CredentialTarget) {
        self.issued_keys.insert(target.clone());
    }

    pub(super) fn bind(
        &self,
        origin: &Origin,
        targets: Vec<CredentialTarget>,
    ) -> SealedCredentialAuthority {
        let targets = targets
            .into_iter()
            .map(|target| {
                let (matches_issuance, connection_ref) = match &target {
                    CredentialTarget::Mint {
                        mint_op_id,
                        provider_identity,
                        request_digest,
                    } => (
                        provider_identity == &self.issuer
                            && self.issuance.as_ref().is_some_and(|issuance| {
                                &issuance.mint_op_id == mint_op_id
                                    && &issuance.request_digest == request_digest
                            }),
                        self.issuance_connection.clone(),
                    ),
                    CredentialTarget::Key {
                        provider_key_id, ..
                    } => (
                        self.issued_keys.contains(&target),
                        self.connections
                            .get(provider_key_id)
                            .cloned()
                            .or_else(|| self.issuance_connection.clone()),
                    ),
                };
                SealedCredentialTargetAuthority {
                    target,
                    issuance: matches_issuance.then(|| self.issuance.clone()).flatten(),
                    connection_ref: matches_issuance.then_some(connection_ref).flatten(),
                    original_grant: matches_issuance.then_some(self.grant).flatten(),
                }
            })
            .collect();
        SealedCredentialAuthority {
            owner_id: origin.owner_id.clone(),
            sandbox_id: origin.sandbox_id.clone(),
            targets,
        }
    }
}
