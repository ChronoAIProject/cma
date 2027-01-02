//! Reserve a readable policy fence before a foreign personal Share changes.
use super::super::reference_rules::{share_policy_fence, SharePolicyFacts, SharePolicyFence};
use super::Error;
use crate::store::{durability::majority_collection, resource_access::records};
use layer2_core::{resource_access::ResourceShare, SandboxId};
use mongodb::{
    bson::{doc, Document},
    Database,
};

/// This is a concurrency fence, not a content redaction. Policy-first ordering
/// keeps policy.revision >= share.revision in every visible intermediate state.
/// A failed later Share CAS may leave an extra policy increment, just as an
/// admission fence can be touched without creating a new resource.
// formal: core — Reserve only the exact retained Share policy and its current personal Sandbox. | MongoDB and Sandbox ownership | Use the checked revision plan before qualifying the live Sandbox, and apply the original snapshot compare-and-swap. | store::account_erasure::reference_rules::share_policy_fence
pub(super) async fn reserve(
    db: &Database,
    sandbox_id: &SandboxId,
    share: &ResourceShare,
) -> Result<bool, Error> {
    const NAME: &str = "resource_policies";
    let policies = majority_collection::<Document>(db, NAME);
    let stored = policies.find_one(doc! {"_id":sandbox_id.as_str()}).await?;
    let sandbox = majority_collection::<Document>(db, "sandboxes")
        .find_one(doc! {"_id":sandbox_id.as_str()})
        .await?;
    let Some(row) = stored else {
        // Old standalone Share evidence may outlive its root and sidecar. It
        // cannot establish an accessible resource scope without that root.
        return match share_policy_fence(None, sandbox.is_some(), share.revision) {
            SharePolicyFence::Standalone => Ok(true),
            _ => Err(Error::InvalidRecord(NAME)),
        };
    };
    let mut policy = records::read_policy(&row).map_err(|_| Error::InvalidRecord(NAME))?;
    let plan = share_policy_fence(
        Some(SharePolicyFacts {
            revision: policy.revision,
            expected_sandbox: policy.sandbox_id == *sandbox_id,
            expected_owner: policy.owner == share.owner,
        }),
        sandbox.is_some(),
        share.revision,
    );
    if plan == SharePolicyFence::WrongPolicy {
        return Err(Error::InvalidRecord(NAME));
    }
    if let Some(row) = sandbox {
        let sandbox = crate::store::sandboxes::read_sandbox(&row)
            .map_err(|_| Error::InvalidRecord("sandboxes"))?;
        if !policy
            .personal_owner_of(&sandbox)
            .map_err(|_| Error::InvalidRecord(NAME))?
        {
            return Err(Error::InvalidRecord(NAME));
        }
    }
    let SharePolicyFence::Advance(revision) = plan else {
        return Err(Error::InvalidRecord(NAME));
    };
    policy.revision = revision;
    let mut replacement = row.clone();
    replacement.extend(records::policy_document(&policy).map_err(|_| Error::InvalidRecord(NAME))?);
    let result = policies
        .replace_one(
            doc! {"_id":sandbox_id.as_str(),"$expr":{"$eq":["$$ROOT",{"$literal":row}]}},
            replacement,
        )
        .await?;
    Ok(result.matched_count == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_fence_requires_the_actual_owner_root_and_revision() {
        let policy = SharePolicyFacts {
            revision: 9,
            expected_sandbox: true,
            expected_owner: true,
        };
        assert_eq!(
            share_policy_fence(None, false, 9),
            SharePolicyFence::Standalone
        );
        assert_eq!(
            share_policy_fence(None, true, 9),
            SharePolicyFence::WrongPolicy
        );
        assert_eq!(
            share_policy_fence(Some(policy), true, 9),
            SharePolicyFence::Advance(10)
        );
        assert_eq!(
            share_policy_fence(Some(policy), true, 10),
            SharePolicyFence::WrongPolicy
        );
        for invalid in [
            SharePolicyFacts {
                expected_owner: false,
                ..policy
            },
            SharePolicyFacts {
                expected_sandbox: false,
                ..policy
            },
        ] {
            assert_eq!(
                share_policy_fence(Some(invalid), false, 9),
                SharePolicyFence::WrongPolicy
            );
        }
        let last = SharePolicyFacts {
            revision: i64::MAX as u64 - 1,
            ..policy
        };
        assert_eq!(
            share_policy_fence(Some(last), true, 9),
            SharePolicyFence::Advance(i64::MAX as u64)
        );
        let exhausted = SharePolicyFacts {
            revision: i64::MAX as u64,
            ..policy
        };
        assert_eq!(
            share_policy_fence(Some(exhausted), true, 9),
            SharePolicyFence::RevisionUnavailable
        );
    }
}
