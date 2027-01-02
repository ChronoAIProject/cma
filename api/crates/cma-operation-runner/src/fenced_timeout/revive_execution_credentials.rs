//! Resolve the retained Revive material and funding results before reservation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_execution_credentials_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevivePreparationFailure {
    Retry,
    Fatal,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReviveMaterialRead<Material, Authority> {
    Issued {
        generation: u64,
        material: Result<Material, RevivePreparationFailure>,
    },
    Retained {
        authority: Authority,
        material: Result<Option<Material>, RevivePreparationFailure>,
    },
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReviveExecutionCredential<Material, Authority> {
    pub material: Material,
    pub renewed: Option<Authority>,
}

// Rule — Preserve the observed read failure, and fund only exact issued or retained credential material.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires revive_material_questions(&read, qualify_issued, qualify_retained),
    ensures qualify_revive_execution_credentials_rule(&read, qualify_issued, qualify_retained, &result),
))]
pub fn qualify_revive_execution_credentials<Material, Retained, Renewed>(
    read: ReviveMaterialRead<Material, Retained>,
    qualify_issued: impl FnOnce((u64, &Material)) -> Option<Renewed>,
    qualify_retained: impl FnOnce((Retained, &Material)) -> bool,
) -> Result<ReviveExecutionCredential<Material, Renewed>, RevivePreparationFailure> {
    match read {
        ReviveMaterialRead::Issued { generation, material } => {
            let material = material?;
            let renewed = qualify_issued((generation, &material))
                .ok_or(RevivePreparationFailure::Fatal)?;
            Ok(ReviveExecutionCredential { material, renewed: Some(renewed) })
        }
        ReviveMaterialRead::Retained { authority, material } => {
            let material = material?.ok_or(RevivePreparationFailure::Fatal)?;
            if !qualify_retained((authority, &material)) {
                return Err(RevivePreparationFailure::Fatal);
            }
            Ok(ReviveExecutionCredential { material, renewed: None })
        }
        ReviveMaterialRead::Refused => Err(RevivePreparationFailure::Fatal),
    }
}

// Rule — Use the exact funding reply before reading the retained Home, and pass both to the receiver reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires funding.is_ok() ==> super::revive_home_requests::one_revive_answer(read_home, ()),
    ensures revive_funded_home_rule(&funding, read_home, &result),
))]
pub fn revive_funded_home<Funding, Home>(
    funding: Result<Funding, ()>,
    read_home: impl FnOnce(()) -> Option<Home>,
) -> Result<(Funding, Home), RevivePreparationFailure> {
    let Ok(funding) = funding else {
        return Err(RevivePreparationFailure::Retry);
    };
    let home = read_home(()).ok_or(RevivePreparationFailure::Fatal)?;
    Ok((funding, home))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReviveMaterialCustody<'a, Source, Authority> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub source: &'a Source,
    pub authority: &'a Authority,
}

// Rule — Material needs the exact Sandbox, owner and source, valid source and connection observations, and full retained authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires revive_custody_questions(&actual, &expected, source_eq, source_valid, connection_valid, authority_eq),
    ensures revive_material_custody_rule(&actual, &expected, source_valid, connection_valid, result),
))]
pub fn revive_material_custody<'a, Source, Authority>(
    actual: ReviveMaterialCustody<'a, Source, Authority>,
    expected: ReviveMaterialCustody<'a, Source, Authority>,
    source_eq: impl FnOnce((&'a Source, &'a Source)) -> bool,
    source_valid: impl FnOnce(()) -> bool,
    connection_valid: impl FnOnce(()) -> bool,
    authority_eq: impl FnOnce((&'a Authority, &'a Authority)) -> bool,
) -> bool {
    actual.sandbox == expected.sandbox
        && actual.owner == expected.owner
        && source_eq((actual.source, expected.source))
        && source_valid(())
        && connection_valid(())
        && authority_eq((actual.authority, expected.authority))
}
