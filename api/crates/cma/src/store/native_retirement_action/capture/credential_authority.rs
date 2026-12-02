use std::collections::BTreeSet;

use layer2_core::sandbox::{RetirementAuthorityVersion, Sandbox};
use layer3_adapter::GithubCredentialRoute;

use super::{
    decode, invalid, BTreeMap, CredentialIssuance, CredentialTarget, Document, Origin,
    RetirementApplyError,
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

    pub(super) fn record_key_custody(
        &mut self,
        key: &str,
        generation: Option<u64>,
        row: &Document,
    ) -> Result<(), RetirementApplyError> {
        if self
            .issuance
            .as_ref()
            .is_some_and(|issued| Some(issued.generation) == generation)
            && row
                .get("github_route")
                .is_some_and(|route| *route != mongodb::bson::Bson::Null)
        {
            let route: GithubCredentialRoute = decode(row, "github_route")?;
            if !route.is_valid() {
                return Err(invalid("invalid retirement credential route"));
            }
            if self
                .issuance_connection
                .as_ref()
                .is_some_and(|connection| connection != &route.service_id)
            {
                return Err(invalid(
                    "retirement credential connection crosses original issuance",
                ));
            }
            self.connections.insert(key.to_owned(), route.service_id);
        }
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
