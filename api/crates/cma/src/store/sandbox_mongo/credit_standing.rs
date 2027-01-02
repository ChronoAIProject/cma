//! Page the current owners of active Sandboxes for standing refresh.

use super::MongoSandboxStore;
use cma_access::credit_interrupt::credit_preflight_allowed;
use cma_core_store::credit_standing::{
    CheckParentCredit, CreditAdmission, CreditPreflight, CreditStart, CreditStopAction,
    CreditStopTarget,
};
use futures_util::TryStreamExt;
use layer2_core::{
    sandbox::{store::SandboxStoreError, Sandbox, SandboxStatus},
    AgentId, Caller, Capability, SandboxId, SubjectId,
};
use mongodb::{
    bson::{doc, Bson},
    error::{Error, Result},
    Database,
};

const PAGE_LIMIT: i64 = 100;

/// Lend the standing of this store to an admission of the core store.
pub(in crate::store) const CHECK_PARENT_CREDIT: CheckParentCredit<MongoSandboxStore> =
    |store, session, parent, preflight| {
        Box::pin(store.check_parent_credit(session, parent, preflight))
    };

#[cfg(test)]
mod tests;

impl MongoSandboxStore {
    // formal: blocked — Read the Agent and admit a payer lookup for the exact owner with access or an operator. | MongoDB Agent lookup and Access rule | Pass the actual subject, owner and grants to credit_preflight_allowed before reading the Sandbox payer. | store::agent_admission::mongo_integration_tests::worktree_recovery::worktree_recovery_checks_credit_only_for_an_admitted_caller
    pub(in crate::store) async fn credit_preflight_for_agent(
        &self,
        id: &AgentId,
        caller: &Caller,
    ) -> Result<Option<CreditPreflight>> {
        if self.credit_standing().is_none() {
            return Ok(None);
        }
        let Some(row) = self.agents.find_one(doc! { "_id": id.as_str() }).await? else {
            return Ok(None);
        };
        let agent = crate::store::agents::read_agent(&row).map_err(Error::custom)?;
        if !credit_preflight_allowed(
            &caller.subject,
            &agent.owner,
            caller.authorization.allows(Capability::ControlAnySandbox),
            caller.authorization.allows(Capability::UseOwnSandboxes),
        ) {
            return Ok(None);
        }
        self.credit_preflight_for_sandbox(&agent.sandbox_id).await
    }

    pub(in crate::store) async fn fresh_runtime_credit(
        &self,
        payer: &SubjectId,
    ) -> Result<Option<CreditPreflight>> {
        self.credit_preflight(payer, CreditStart::FreshRuntime)
            .await
    }

    pub(in crate::store) async fn check_fresh_runtime_credit(
        &self,
        session: &mut mongodb::ClientSession,
        parent: &Sandbox,
        preflight: Option<&CreditPreflight>,
    ) -> Result<std::result::Result<(), SandboxStoreError>> {
        let fresh = preflight.filter(|check| check.start == CreditStart::FreshRuntime);
        Ok(credit_result(
            self.read_credit_admission(session, &parent.owner, fresh)
                .await?,
        ))
    }

    pub(in crate::store) async fn check_cached_credit(
        &self,
        session: &mut mongodb::ClientSession,
        parent: &Sandbox,
    ) -> mongodb::error::Result<std::result::Result<(), SandboxStoreError>> {
        let cached = CreditPreflight {
            payer: parent.owner.clone(),
            start: CreditStart::Ordinary,
            read: cma_core_store::credit_standing::CreditRead::Cached,
        };
        self.check_parent_credit(session, parent, Some(&cached))
            .await
    }

    pub(in crate::store) async fn credit_preflight_for_sandbox(
        &self,
        sandbox: &SandboxId,
    ) -> Result<Option<CreditPreflight>> {
        if self.credit_standing().is_none() {
            return Ok(None);
        }
        let Some(parent) = self
            .sandboxes
            .find_one(doc! { "_id": sandbox.as_str() })
            .await?
        else {
            return Ok(None);
        };
        let parent = crate::store::sandboxes::read_sandbox(&parent).map_err(Error::custom)?;
        self.credit_preflight(&parent.owner, credit_start(&parent))
            .await
    }

    pub(in crate::store) async fn check_parent_credit(
        &self,
        session: &mut mongodb::ClientSession,
        parent: &Sandbox,
        preflight: Option<&CreditPreflight>,
    ) -> Result<std::result::Result<(), SandboxStoreError>> {
        let preflight = preflight.filter(|check| {
            check.start == credit_start(parent) || check.start == CreditStart::FreshRuntime
        });
        Ok(credit_result(
            self.read_credit_admission(session, &parent.owner, preflight)
                .await?,
        ))
    }

    pub(crate) async fn require_credit_standing(
        database: &Database,
    ) -> std::result::Result<(), &'static str> {
        use cma_usage::credit_standing::CREDIT_STANDING_COLLECTION;

        if !crate::store::migrations::credit_standing::inspect(database)
            .await?
            .is_empty()
        {
            return Err("account credit standing schema must be migrated");
        }
        let status = database
            .run_command(doc! { "connectionStatus": 1, "showPrivileges": true })
            .await
            .map_err(|_| "account credit standing authority unavailable")?;
        let required = doc! { "privileges": [{
            "resource": { "db": database.name(), "collection": CREDIT_STANDING_COLLECTION },
            "actions": ["find", "insert", "update", "remove", "listIndexes"],
        }] };
        cma_service_auth::mongodb_authority::verify_shared_schema(
            &status,
            database.name(),
            &required,
        )
        .map_err(|_| "account credit standing authority is incomplete")
    }

    /// Discover candidates only. The guarded stop writer rechecks the same
    /// payer, birth and generation on its own transaction before every effect.
    // formal: blocked — mongodb::Cursor supplies scanned IDs to CreditTargetScan::record and CreditTargetScan::next. The Sandbox decoder supplies bindings to credit_target_generation. | credit_target_scan_advances_over_invalid_rows_and_preserves_the_exact_generation
    pub(crate) async fn active_credit_target_page(
        &self,
        payer: &SubjectId,
        after: &str,
    ) -> Result<(Vec<CreditStopTarget>, Option<String>)> {
        let mut rows = self
            .sandboxes
            .find(doc! {
                "owner": payer.as_str(),
                "_id": { "$gt": after },
                "status": SandboxStatus::Active.as_str(),
                "retired_at": Bson::Null,
                // Mongo equality can also match an array element.
                "$expr": { "$and": [
                    { "$eq": [{ "$type": "$owner" }, "string"] },
                    { "$eq": [{ "$type": "$status" }, "string"] },
                    { "$eq": [{ "$type": "$_id" }, "string"] },
                ] },
            })
            .sort(doc! { "_id": 1 })
            .limit(PAGE_LIMIT)
            .await?;
        use cma_usage::credit_active_sweep::{credit_target_generation, start_credit_target_scan};

        let mut targets = Vec::new();
        let mut scanned = start_credit_target_scan();
        while let Some(row) = rows.try_next().await? {
            let id = row.get_str("_id").map_err(Error::custom)?;
            scanned.record(id.to_owned());
            let sandbox = match crate::store::sandboxes::read_sandbox(&row) {
                Ok(sandbox) => sandbox,
                Err(_) => {
                    tracing::warn!("could not read an Active Sandbox credit-stop target");
                    continue;
                }
            };
            let Some(runtime_generation) = credit_target_generation(
                sandbox
                    .runtime
                    .and_then(|runtime| runtime.provision_generation),
            ) else {
                continue;
            };
            targets.push(CreditStopTarget {
                sandbox: sandbox.id,
                sandbox_created_at: sandbox.created_at,
                runtime_generation,
                action: CreditStopAction::Pause,
            });
        }
        let next_after = scanned.next(PAGE_LIMIT as u64);
        Ok((targets, next_after))
    }

    pub(crate) async fn active_credit_owner_page(
        &self,
        after: &str,
    ) -> Result<(Vec<SubjectId>, Option<String>)> {
        let mut rows = self
            .sandboxes
            .find(doc! {
                "owner": { "$gt": after },
                // The aggregation $type tests the field itself, including arrays.
                // https://www.mongodb.com/docs/manual/reference/operator/aggregation/type/
                "$expr": { "$eq": [{ "$type": "$owner" }, "string"] },
                "status": SandboxStatus::Active.as_str(),
                "retired_at": Bson::Null,
            })
            .sort(doc! { "owner": 1, "_id": 1 })
            .projection(doc! { "_id": 0, "owner": 1 })
            .limit(PAGE_LIMIT)
            .await?;
        let mut owners = Vec::new();
        let mut count = 0;
        while let Some(row) = rows.try_next().await? {
            let owner = row.get_str("owner").map_err(Error::custom)?;
            if owners
                .last()
                .is_none_or(|previous: &SubjectId| previous.as_str() != owner)
            {
                owners.push(SubjectId::new(owner));
            }
            count += 1;
        }
        // The cursor names the last payer processed. Skipping the rest of
        // that payer's Sandboxes still checks that payer on every full pass.
        let next_after = if count == PAGE_LIMIT {
            owners.last().map(|payer| payer.as_str().to_owned())
        } else {
            None
        };
        Ok((owners, next_after))
    }
}

fn credit_start(parent: &Sandbox) -> CreditStart {
    match parent.status {
        SandboxStatus::Paused | SandboxStatus::Pausing => CreditStart::FreshRuntime,
        _ => CreditStart::Ordinary,
    }
}

pub(in crate::store) fn credit_result(
    decision: CreditAdmission,
) -> std::result::Result<(), SandboxStoreError> {
    match decision {
        CreditAdmission::Allowed => Ok(()),
        CreditAdmission::Restricted => Err(SandboxStoreError::CreditRestricted),
        CreditAdmission::Unavailable => Err(SandboxStoreError::Unavailable(
            "owner credit standing is unavailable".into(),
        )),
    }
}
