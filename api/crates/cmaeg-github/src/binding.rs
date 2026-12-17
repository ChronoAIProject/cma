use crate::ValidationError as Error;

const MAX_REPOSITORIES: usize = 256;

pub fn validate_binding(
    installation_id: u64,
    account_id: Option<u64>,
    repository_ids: Option<&[u64]>,
) -> Result<u64, Error> {
    let account_id = account_id.filter(|id| *id > 0).ok_or(Error::Invalid)?;
    let repository_ids = repository_ids.ok_or(Error::Invalid)?;
    if installation_id == 0 {
        return Err(Error::Invalid);
    }
    validate_repository_ids(repository_ids)?;
    Ok(account_id)
}

pub fn validate_binding_verification(
    expected_version: u64,
    evidence_ref: &str,
    repository_ids: &[u64],
) -> Result<(), Error> {
    if expected_version == 0
        || evidence_ref.trim().is_empty()
        || evidence_ref.len() > 512
        || evidence_ref.chars().any(char::is_control)
    {
        return Err(Error::Invalid);
    }
    validate_repository_ids(repository_ids)
}

fn validate_repository_ids(repository_ids: &[u64]) -> Result<(), Error> {
    if repository_ids.is_empty()
        || repository_ids.len() > MAX_REPOSITORIES
        || repository_ids.contains(&0)
        || repository_ids
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != repository_ids.len()
    {
        return Err(Error::Invalid);
    }
    Ok(())
}
