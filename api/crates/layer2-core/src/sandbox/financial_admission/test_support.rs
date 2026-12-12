use std::{collections::VecDeque, sync::Mutex};

use super::{
    FinancialAdmission, FinancialAdmissionError, FinancialPayer, RestrictionReason, SpendingAction,
};
use crate::SubjectId;

type Decision = Result<(), FinancialAdmissionError>;

pub(crate) fn restricted() -> FinancialAdmissionError {
    FinancialAdmissionError::Restricted {
        reason: RestrictionReason::BufferExceeded,
        account_ref: "synthetic-account".into(),
        standing_revision: 42,
        top_up_url: url::Url::parse("https://identity.example/billing/top-up")
            .map(Box::new)
            .unwrap(),
    }
}

pub(crate) struct ScriptedStanding {
    decisions: Mutex<VecDeque<Decision>>,
    calls: Mutex<Vec<(SubjectId, SpendingAction)>>,
}

impl ScriptedStanding {
    pub(crate) fn new(decisions: impl IntoIterator<Item = Decision>) -> Self {
        Self {
            decisions: Mutex::new(decisions.into_iter().collect()),
            calls: Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn assert_calls(&self, expected: &[(SubjectId, SpendingAction)]) {
        assert_eq!(&*self.calls.lock().unwrap(), expected);
    }
}

#[async_trait::async_trait]
impl FinancialAdmission for ScriptedStanding {
    async fn require_current(&self, payer: FinancialPayer<'_>, action: SpendingAction) -> Decision {
        self.calls
            .lock()
            .unwrap()
            .push((payer.subject().clone(), action));
        self.decisions
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected financial standing read")
    }
}
