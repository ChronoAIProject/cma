//! Recording standing port for transaction admission fixtures.

use cma_core_store::credit_standing::{
    CreditAdmission, CreditObservation, CreditPreflight, CreditRead, CreditStart, CreditStopTarget,
    OwnerCreditStanding,
};
use layer2_core::SubjectId;
use mongodb::{error::Result, ClientSession};
use std::sync::Mutex;

pub(in crate::store) struct FreshRuntimeStanding {
    start: CreditStart,
    verdict: Mutex<CreditAdmission>,
    calls: Mutex<Vec<(&'static str, SubjectId)>>,
}

impl FreshRuntimeStanding {
    pub(in crate::store) fn new(verdict: CreditAdmission) -> Self {
        Self::for_start(CreditStart::FreshRuntime, verdict)
    }

    pub(in crate::store) fn for_start(start: CreditStart, verdict: CreditAdmission) -> Self {
        Self {
            start,
            verdict: Mutex::new(verdict),
            calls: Mutex::new(Vec::new()),
        }
    }

    pub(in crate::store) fn set(&self, verdict: CreditAdmission) {
        *self.verdict.lock().unwrap() = verdict;
    }

    pub(in crate::store) fn calls(&self) -> Vec<(&'static str, SubjectId)> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl OwnerCreditStanding for FreshRuntimeStanding {
    async fn preflight(&self, payer: &SubjectId, start: CreditStart) -> Result<CreditPreflight> {
        assert_eq!(start, self.start);
        self.calls
            .lock()
            .unwrap()
            .push(("preflight", payer.clone()));
        let read = match *self.verdict.lock().unwrap() {
            CreditAdmission::Unavailable => CreditRead::Unknown,
            CreditAdmission::Allowed | CreditAdmission::Restricted => {
                let observed_at_ms =
                    u64::try_from(mongodb::bson::DateTime::now().timestamp_millis()).unwrap();
                CreditRead::Refreshed(CreditObservation {
                    revision: 7,
                    restricted_since_revision: None,
                    observed_at_ms,
                    valid_until_ms: observed_at_ms + 10_000,
                })
            }
        };
        Ok(CreditPreflight {
            payer: payer.clone(),
            start,
            read,
        })
    }

    async fn read_admission_in_session(
        &self,
        _: &mut ClientSession,
        payer: &SubjectId,
        preflight: &CreditPreflight,
        _: u64,
    ) -> Result<CreditAdmission> {
        assert_eq!(payer, &preflight.payer);
        assert_eq!(preflight.start, self.start);
        self.calls.lock().unwrap().push(("session", payer.clone()));
        Ok(*self.verdict.lock().unwrap())
    }

    async fn refresh_restriction(&self, _: &SubjectId) -> Result<Option<CreditObservation>> {
        panic!("Fresh runtime admission attempted to request stop authority")
    }

    async fn fence_credit_stop_in_session(
        &self,
        _: &mut ClientSession,
        _: &SubjectId,
        _: CreditObservation,
        _: &CreditStopTarget,
        _: u64,
    ) -> Result<bool> {
        panic!("Fresh runtime admission attempted to write standing")
    }
}
