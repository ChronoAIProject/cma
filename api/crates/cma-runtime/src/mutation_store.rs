//! Async supervisor interface. Format selection happens once before serving.
#[cfg(test)]
mod ticket;
pub(crate) use crate::mutation_ledger::ProcessFilter;
#[cfg(test)]
pub(crate) use ticket::Ticket;

use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::mutation_journal as v1;
#[cfg(test)]
use crate::mutation_journal::{Operation, Status};
use crate::mutation_ledger::{Ledger, Mutation};
#[cfg(test)]
use serde::de::DeserializeOwned;
use std::sync::Arc;

pub(crate) struct Store {
    config: RuntimeConfig,
    ledger: Option<Arc<Ledger>>,
    retirement: Option<crate::retirement_format::Reader>,
}
#[derive(Default)]
#[cfg(test)]
pub(crate) struct Cursor {
    scope: u64,
    after: String,
    done: bool,
}
#[derive(Debug)]
#[cfg(test)]
pub(crate) enum Begin<T> {
    New(Ticket),
    Started(Ticket),
    Completed(T),
    Failed(crate::failure::RuntimeError),
    Indeterminate(crate::failure::RuntimeError),
}

impl Store {
    #[cfg(test)]
    pub(crate) async fn close_fixture_ledger(self) {
        if let Some(retirement) = self.retirement {
            retirement.close().await.unwrap();
        }
        let ledger = self
            .ledger
            .expect("HTTP fixture must have an indexed ledger");
        Arc::try_unwrap(ledger)
            .ok()
            .expect("HTTP fixture ledger references must be released before restart")
            .close()
            .await
            .unwrap();
    }

    pub(crate) fn new(config: RuntimeConfig, ledger: Option<Arc<Ledger>>) -> Self {
        Self {
            config,
            ledger,
            retirement: None,
        }
    }
    pub(crate) fn with_retirement(
        mut self,
        retirement: Option<crate::retirement_format::Reader>,
    ) -> Self {
        self.retirement = retirement;
        self
    }
    pub(crate) async fn observation(
        &self,
    ) -> Result<cma_runtime_wire::runtime_ledger_status::RuntimeLedgerStatus> {
        match &self.ledger {
            Some(_) => self.mutation_ledger()?.observation().await,
            None => {
                self.verify()?;
                Ok(cma_runtime_wire::runtime_ledger_status::RuntimeLedgerStatus::LegacyMigrationRequired)
            }
        }
    }
    pub(crate) fn verify(&self) -> Result<()> {
        match &self.retirement {
            Some(retirement) => retirement.verify()?,
            None => crate::retirement_format::require_absent(&self.config)?,
        }
        if let Some(ledger) = &self.ledger {
            ledger.verify()?;
        }
        Ok(())
    }

    /// Check after acquiring the operation gate and before any admitted effect.
    /// Startup's successful check cannot authorize work after a later intent.
    pub(crate) async fn require_serving(&self) -> Result<()> {
        self.verify()?;
        if let Some(retirement) = &self.retirement {
            retirement.require_ready().await?;
        }
        Ok(())
    }

    /// Check the verified retirement archive after the caller's fence preflight.
    pub(crate) async fn authorize_retired_mutation(&self, mutation: &Mutation) -> Result<()> {
        self.verify()?;
        if let Some(retirement) = &self.retirement {
            retirement.authorize_retired_mutation(mutation).await?;
        }
        Ok(())
    }

    /// Current ledger clients require an indexed store on the bound persistent home.
    pub(crate) fn mutation_ledger(&self) -> Result<&Ledger> {
        self.verify()?;
        let ledger = self.ledger.as_deref().ok_or_else(|| {
            RuntimeError::unavailable(
                "runtime_mutation_ledger_required",
                "fenced runtime mutation requires a published indexed ledger",
            )
        })?;
        crate::persistent_home::verify(&self.config)?.ok_or_else(|| {
            RuntimeError::rejected(
                "runtime_mutation_home_required",
                "current runtime ledger requires a bound persistent home",
            )
        })?;
        Ok(ledger)
    }
    #[cfg(test)]
    pub(crate) async fn admit(&self, fence: u64, operations: &[Operation]) -> Result<()> {
        self.authorize_retirement(operations).await?;
        match &self.ledger {
            Some(ledger) => {
                crate::persistent_home::verify(&self.config)?;
                ledger.admit(fence, operations.to_vec()).await
            }
            None => match operations {
                [operation] => crate::mutation_authority::admit(&self.config, fence, operation),
                _ => crate::mutation_authority::admit_many(&self.config, fence, operations),
            },
        }
    }
    #[cfg(test)]
    pub(crate) async fn admitted(&self, operation: &Operation) -> Result<bool> {
        self.authorize_retirement(std::slice::from_ref(operation))
            .await?;
        match &self.ledger {
            Some(ledger) => ledger.admitted(operation.clone()).await,
            None => v1::admitted(&self.config, operation),
        }
    }

    #[cfg(test)]
    pub(crate) async fn begin<T: DeserializeOwned>(
        &self,
        operation: &Operation,
    ) -> Result<Begin<T>> {
        self.authorize_retirement(std::slice::from_ref(operation))
            .await?;
        let Some(ledger) = &self.ledger else {
            return v1::begin(&self.config, operation).map(|begin| match begin {
                v1::Begin::New(t) => Begin::New(Ticket::legacy(t)),
                v1::Begin::Started(t) => Begin::Started(Ticket::legacy(t)),
                v1::Begin::Completed(r) => Begin::Completed(r),
                v1::Begin::Failed(e) => Begin::Failed(e),
                v1::Begin::Indeterminate(e) => Begin::Indeterminate(e),
            });
        };
        let entry = ledger.begin(operation.clone()).await?;
        Ok(match entry.record.status() {
            Status::Started => {
                let ticket = Ticket::indexed(Arc::clone(ledger), entry.record);
                if entry.new {
                    Begin::New(ticket)
                } else {
                    Begin::Started(ticket)
                }
            }
            Status::Completed => Begin::Completed(entry.record.receipt()?),
            Status::Failed => Begin::Failed(entry.record.error()?),
            Status::Indeterminate => Begin::Indeterminate(entry.record.error()?),
        })
    }
    #[cfg(test)]
    pub(crate) async fn recovery_fence(&self, operation: &Operation) -> Result<Option<u64>> {
        self.authorize_retirement(std::slice::from_ref(operation))
            .await?;
        match &self.ledger {
            Some(ledger) => ledger.recovery_fence(operation.clone()).await,
            None => crate::mutation_authority::recovery_fence(&self.config, operation),
        }
    }
    #[cfg(test)]
    pub(crate) async fn started(&self, cursor: &mut Cursor) -> Result<Vec<Operation>> {
        self.require_serving().await?;
        if cursor.done {
            return Ok(Vec::new());
        }
        let Some(ledger) = &self.ledger else {
            cursor.done = true;
            return v1::started(&self.config);
        };
        loop {
            let rows = ledger
                .started_page(cursor.scope, cursor.after.clone())
                .await?;
            if let Some(last) = rows.last() {
                cursor.after = last.operation().operation_id;
                return Ok(rows.into_iter().map(|row| row.operation()).collect());
            }
            if cursor.scope == 0 && self.config.home_identity.is_some() {
                cursor.scope = self.config.generation;
                cursor.after.clear();
            } else {
                cursor.done = true;
                return Ok(Vec::new());
            }
        }
    }
    pub(crate) async fn active(&self, filter: ProcessFilter) -> Result<bool> {
        self.verify()?;
        if let Some(ledger) = &self.ledger {
            return ledger.active(filter).await;
        }
        Ok(v1::active_agents(&self.config)?
            .iter()
            .any(|agent| match &filter {
                #[cfg(test)]
                ProcessFilter::Any => true,
                ProcessFilter::Agent(id) => agent.agent_id == *id,
                ProcessFilter::Worktree(path) => {
                    std::path::Path::new(&agent.cwd) == std::path::Path::new(path)
                }
                ProcessFilter::Workspace(path) => {
                    std::path::Path::new(&agent.cwd).starts_with(path)
                }
            }))
    }

    #[cfg(test)]
    async fn authorize_retirement(&self, operations: &[Operation]) -> Result<()> {
        self.verify()?;
        if let Some(retirement) = &self.retirement {
            retirement.authorize(operations).await?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) async fn close_retirement(self) -> Result<()> {
        if let Some(retirement) = self.retirement {
            retirement.close().await?;
        }
        Ok(())
    }
}
