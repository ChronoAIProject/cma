use super::*;

pub(super) fn revive_credential_condition(
    sandbox: &Sandbox,
    generation: u64,
) -> Result<Document, CredentialCustodyError> {
    let credential = &sandbox.credential;
    let scope_sha256 = layer2_core::profiles::content_digest(&(
        &credential.source,
        credential.effective_reaches(),
        credential.selected_connection(),
        credential.service_access_generation_floor(),
    ))
    .map_err(unavailable)?;
    let admitted = doc! {
        "generation": i64::try_from(generation).map_err(unavailable)?,
        "scope_sha256": scope_sha256,
    };
    Ok(doc! {
        "owner": sandbox.owner.as_str(),
        "record.credential": bson::serialize_to_document(credential).map_err(unavailable)?,
        "$expr": { "$eq": ["$op_revive_credential_renewal", { "$literal": admitted }] },
    })
}

// formal: no decision — Borrow the fields of each source and keep its exact variant.
pub(super) fn issued_source(source: &SandboxCredentialSource) -> IssuedCredentialSource<'_> {
    match source {
        SandboxCredentialSource::Managed => IssuedCredentialSource::Managed,
        SandboxCredentialSource::ManagedConnection { initial } => {
            IssuedCredentialSource::ManagedConnection {
                service: initial.selection.service.as_str(),
                connection: &initial.selection.connection_id,
                access: match initial.requirement {
                    RepositoryCredentialRequirement::PublicRepositoryWrite => {
                        IssuedRepositoryAccess::PublicWrite
                    }
                    RepositoryCredentialRequirement::PrivateRepositoryRead => {
                        IssuedRepositoryAccess::PrivateRead
                    }
                },
                repository: &initial.repository,
            }
        }
        SandboxCredentialSource::Provided { key_sha256 } => {
            IssuedCredentialSource::Provided(key_sha256)
        }
        SandboxCredentialSource::Binding {
            binding_id,
            tool_endpoint,
        } => IssuedCredentialSource::Binding {
            id: binding_id,
            tool_endpoint: tool_endpoint.as_deref(),
        },
    }
}
