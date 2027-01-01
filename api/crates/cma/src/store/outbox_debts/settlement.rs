use super::*;
use cma_core_store::outbox_debt_transaction::DebtSession;
use cma_sandbox_ops::outbox_records::{payable_mint, settlement as proof};

impl OutboxDebtStore {
    // formal: no decision — Lend the rows and the caller's session to Sandbox Ops.
    pub(in crate::store) async fn reference_settled(
        &self,
        tx: &mut ClientSession,
        row: &Document,
        retirement: Option<&Origin>,
    ) -> Result<bool, WriterError> {
        let debts = &mut DebtSession::new(&self.rows, tx);
        proof::reference_settled(debts, row, retirement, super::ROW_CHECKS).await
    }

    // formal: no decision — Lend the rows and the caller's session to Sandbox Ops.
    pub(in crate::store) async fn reference_payable_mint(
        &self,
        tx: &mut ClientSession,
        row: &Document,
        retirement: &Origin,
        mint: &CredentialTarget,
    ) -> Result<bool, WriterError> {
        let debts = &mut DebtSession::new(&self.rows, tx);
        payable_mint::reference_payable_mint(debts, row, retirement, mint, super::ROW_CHECKS).await
    }
}

#[cfg(test)]
#[path = "settlement/payable_mint_tests.rs"]
mod payable_mint_tests;
