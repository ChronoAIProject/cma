//! Credential routes for Auth command admission and retained receipts.

use cma_types::authz::Capability;
use cma_types::resource_access::{CredentialContext, CredentialSource, ResourceActor};
use cma_types::{StoreError, SubjectId};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("command_credential_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandAdmissionRoute {
    IdentityProxy,
    RefuseReadCredential,
    Binding,
    Independent,
    VerifyPrincipal,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandReceiptRoute {
    Retained,
    Independent,
    Delegated,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CommandActorRoute<'a> {
    Delegated(&'a SubjectId, &'a str),
    Proxy(&'a SubjectId),
    Api(&'a SubjectId),
    Personal(&'a SubjectId),
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CommandActorPlan<'a> {
    pub standing_subject: Option<&'a SubjectId>,
    pub custody: CommandActorRoute<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HumanCommandAttempt<Output, Successor> {
    Verified {
        output: Output,
        remaining_nanos: Option<u128>,
    },
    Rotated(Successor),
    Revoked,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HumanCommandDecision<Output, Successor> {
    Return(Output),
    Retry(Successor),
    Revoked,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetainedSubjectRead<Subject> {
    Present(Subject),
    Revoked,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BrowserCustodyError {
    Changed,
    PublicationChanged,
    ConsumptionChanged,
    Store(StoreError),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OwnerServiceCustody {
    RetainedPersonal,
    Independent,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetainedOwnerService<'a> {
    Personal,
    Api(&'a [u8]),
    Refuse,
}

// Rule — Input receipts require an independently presented credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == input_receipt_credential_rule(source)))]
pub fn input_receipt_credential_is_allowed<Time>(source: &CredentialSource<Time>) -> bool {
    matches!(source, CredentialSource::Independent { .. })
}

// Rule — Send admission to the distinct trusted custody route selected by the actual credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == command_admission_credential_rule(source)))]
pub fn command_admission_route<Time>(source: &CredentialSource<Time>) -> CommandAdmissionRoute {
    match source {
        CredentialSource::IdentityProxy { .. } => CommandAdmissionRoute::IdentityProxy,
        CredentialSource::RequestBoundRead { .. } => CommandAdmissionRoute::RefuseReadCredential,
        CredentialSource::Binding => CommandAdmissionRoute::Binding,
        CredentialSource::Independent { .. } => CommandAdmissionRoute::Independent,
        CredentialSource::Retained | CredentialSource::Delegated { .. } => {
            CommandAdmissionRoute::VerifyPrincipal
        }
    }
}

// Rule — Only retained, independently presented or delegated custody can support a control receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == command_receipt_credential_rule(source)))]
pub fn command_receipt_route<Time>(source: &CredentialSource<Time>) -> CommandReceiptRoute {
    match source {
        CredentialSource::Retained => CommandReceiptRoute::Retained,
        CredentialSource::Independent { .. } => CommandReceiptRoute::Independent,
        CredentialSource::Delegated { .. } => CommandReceiptRoute::Delegated,
        CredentialSource::Binding
        | CredentialSource::IdentityProxy { .. }
        | CredentialSource::RequestBoundRead { .. } => CommandReceiptRoute::Refuse,
    }
}

// Rule — Select retained custody using the actual actor, delegation and complete authority ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_actor_custody_rule(actor, authority@, result)))]
pub fn command_actor_route<'a>(
    actor: &'a ResourceActor,
    authority: &[u8],
) -> CommandActorRoute<'a> {
    let proxy_prefix = [
        b'n', b'y', b'x', b'i', b'd', b'-', b'p', b'r', b'o', b'x', b'y', b':',
    ];
    let api_prefix = [b'a', b'p', b'i', b':'];
    let proxy = authority.starts_with(&proxy_prefix);
    let api = authority.starts_with(&api_prefix);
    match actor {
        ResourceActor::Api {
            subject,
            delegation_id: Some(grant),
        } => CommandActorRoute::Delegated(subject, grant.as_str()),
        ResourceActor::Api {
            subject,
            delegation_id: None,
        } => {
            if proxy {
                CommandActorRoute::Proxy(subject)
            } else if api {
                CommandActorRoute::Api(subject)
            } else {
                CommandActorRoute::Personal(subject)
            }
        }
        ResourceActor::Human { subject } if !proxy && !api => CommandActorRoute::Personal(subject),
        _ => CommandActorRoute::Refuse,
    }
}

// Rule — Read standing for the actor's exact ordinary subject only when the caller requests it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_actor_plan_rule(actor, authority@, check_account, result)))]
pub fn command_actor_plan<'a>(
    actor: &'a ResourceActor,
    authority: &[u8],
    check_account: bool,
) -> CommandActorPlan<'a> {
    let standing_subject = if check_account {
        actor.ordinary_subject()
    } else {
        None
    };
    CommandActorPlan {
        standing_subject,
        custody: command_actor_route(actor, authority),
    }
}

// Rule — Return only timely verified authority and retry only the first observed rotation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures human_command_attempt_rule(attempt, observed, result)))]
pub fn human_command_attempt<Output, Successor>(
    attempt: u8,
    observed: HumanCommandAttempt<Output, Successor>,
) -> HumanCommandDecision<Output, Successor> {
    match observed {
        HumanCommandAttempt::Verified {
            output,
            remaining_nanos: Some(nanos),
        } if nanos > 0 => HumanCommandDecision::Return(output),
        HumanCommandAttempt::Rotated(successor) if attempt == 0 => {
            HumanCommandDecision::Retry(successor)
        }
        HumanCommandAttempt::Revoked => HumanCommandDecision::Revoked,
        _ => HumanCommandDecision::Unavailable,
    }
}

// Rule — Retain the exact observed subject and distinguish confirmed absence from a failed read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_human_subject_rule(observed, result)))]
pub fn retained_human_subject<Subject, Error>(
    observed: Result<Option<Subject>, Error>,
) -> RetainedSubjectRead<Subject> {
    match observed {
        Ok(Some(subject)) => RetainedSubjectRead::Present(subject),
        Ok(None) => RetainedSubjectRead::Revoked,
        Err(_) => RetainedSubjectRead::Unavailable,
    }
}

// Rule — Read durable custody after a provider result or a publication change only.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures human_provider_custody_read_rule(observed, result)))]
pub fn human_provider_custody_read<Output>(
    observed: Result<Option<Output>, BrowserCustodyError>,
) -> Option<Result<Option<Output>, BrowserCustodyError>> {
    match observed {
        Ok(_) | Err(BrowserCustodyError::PublicationChanged) => Some(observed),
        _ => None,
    }
}

// Rule — Require the exact retained subject and a present, identical verified credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == human_request_custody_rule(observed_subject, retained_subject, observed_token, retained_token)))]
pub fn human_request_custody_matches(
    observed_subject: &str,
    retained_subject: &str,
    observed_token: Option<&str>,
    retained_token: &str,
) -> bool {
    observed_subject == retained_subject && observed_token == Some(retained_token)
}

// Rule — Return only the exact verified request together with its original receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures human_request_with_receipt_rule(request, receipt, result)))]
pub fn human_request_with_receipt<Request, Receipt>(
    request: Option<Request>,
    receipt: Option<Receipt>,
) -> Option<(Request, Receipt)> {
    match (request, receipt) {
        (Some(request), Some(receipt)) => Some((request, receipt)),
        _ => None,
    }
}

// Rule — Owner service authority requires the same human or undelegated API subject.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == owner_service_actor_rule(actor, caller)))]
pub fn owner_service_actor_matches(actor: &ResourceActor, caller: &SubjectId) -> bool {
    match actor {
        ResourceActor::Human { subject }
        | ResourceActor::Api {
            subject,
            delegation_id: None,
        } => subject == caller,
        _ => false,
    }
}

// Rule — Only retained personal or independently presented custody with an expiry may request owner service authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_service_custody_rule(source, result)))]
pub fn owner_service_custody<Time>(source: &CredentialSource<Time>) -> OwnerServiceCustody {
    match source {
        CredentialSource::Retained => OwnerServiceCustody::RetainedPersonal,
        CredentialSource::Independent {
            expires_at: Some(_),
        } => OwnerServiceCustody::Independent,
        _ => OwnerServiceCustody::Refuse,
    }
}

// Rule — Owner service authority requires exactly the observed issuer, subject and credential identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == owner_service_credential_rule(observed, expected)))]
pub fn owner_service_credential_matches(
    observed: Option<&CredentialContext>,
    expected: &CredentialContext,
) -> bool {
    match observed {
        Some(actual) => {
            actual.issuer.as_str() == expected.issuer.as_str()
                && actual.subject == expected.subject
                && actual.credential_id.as_str() == expected.credential_id.as_str()
        }
        None => false,
    }
}

// Rule — Preserve the original authority text under the exact owner service namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_service_authority_rule(original, result)))]
pub fn owner_service_authority_id(original: &str) -> String {
    let mut authority = String::new();
    authority.push_str("owner-");
    authority.push_str(original);
    authority
}

// Rule — Recover retained personal authority or the exact original API suffix from an owner service authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_owner_service_authority_rule(authority@, result)))]
pub fn retained_owner_service_authority_route(authority: &[u8]) -> RetainedOwnerService<'_> {
    let personal = [b'p', b'e', b'r', b's', b'o', b'n', b'a', b'l', b':'];
    let owner_api = [b'o', b'w', b'n', b'e', b'r', b'-', b'a', b'p', b'i', b':'];
    if authority.starts_with(&personal) {
        RetainedOwnerService::Personal
    } else if authority.starts_with(&owner_api) {
        RetainedOwnerService::Api(authority.split_at(6).1)
    } else {
        RetainedOwnerService::Refuse
    }
}

// Rule — Retained service API custody requires the original owner, undelegated actor and exact credential identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == retained_owner_service_context_rule(actor, caller, owner, observed_credential, retained_credential)))]
pub fn retained_owner_service_context_matches(
    actor: &ResourceActor,
    caller: &SubjectId,
    owner: &SubjectId,
    observed_credential: &str,
    retained_credential: &str,
) -> bool {
    caller == owner
        && observed_credential == retained_credential
        && match actor {
            ResourceActor::Api {
                subject,
                delegation_id: None,
            } => subject == owner,
            _ => false,
        }
}

// Rule — Recovered owner authority is the same retained, unbound human with permission to use their Sandboxes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_personal_owner_actor_rule(owner, subject, binding, source, grants, result)))]
pub fn retained_personal_owner_actor<Binding, Time>(
    owner: SubjectId,
    subject: &SubjectId,
    binding: Option<&Binding>,
    source: &CredentialSource<Time>,
    grants: &[Capability],
) -> Option<ResourceActor> {
    if &owner == subject
        && binding.is_none()
        && matches!(source, CredentialSource::Retained)
        && grants.contains(&Capability::UseOwnSandboxes)
    {
        Some(ResourceActor::Human { subject: owner })
    } else {
        None
    }
}
