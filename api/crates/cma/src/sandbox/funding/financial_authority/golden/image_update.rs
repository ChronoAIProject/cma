use std::{collections::VecDeque, sync::Mutex};

use super::reconciler::{standing, standing_server};
use super::*;
use crate::sandbox::funding::{
    reconcile::StandingReconciler,
    standing_wire::{Action, FundingState},
    NoopFundingAdapter,
};

pub(in crate::sandbox) struct ImageUpdateStanding {
    pub(in crate::sandbox) funding: Arc<StandingReconciler>,
    authority: Arc<FinancialAuthority>,
    owner: OwnerRef,
    replies: Arc<Mutex<VecDeque<Standing>>>,
    server: tokio::task::JoinHandle<()>,
}

impl ImageUpdateStanding {
    pub(in crate::sandbox) async fn new(
        store: &Arc<MongoSandboxStore>,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Self {
        let owner = OwnerRef {
            issuer: "https://identity.example".into(),
            subject: sandbox.owner.to_string(),
            kind: OwnerKind::User,
        };
        let replies = Arc::new(Mutex::new(VecDeque::new()));
        let (mut authority, server) = standing_server(store, &owner, replies.clone()).await;
        Arc::get_mut(&mut authority).unwrap().enforcement = true;
        Self {
            funding: Arc::new(StandingReconciler::new(
                Arc::new(NoopFundingAdapter),
                authority.clone(),
                None,
            )),
            authority,
            owner,
            replies,
            server,
        }
    }

    pub(in crate::sandbox) fn allow(&self, revision: u64) {
        let response = self.observation(revision);
        self.replies.lock().unwrap().push_back(response);
    }

    pub(in crate::sandbox) fn restrict(&self, revision: u64) {
        let mut response = self.observation(revision);
        response.reason_code = Reason::BufferExceeded;
        response.funding_state = FundingState::Restricted;
        response.allowed_actions.retain(|action| !action.spends());
        self.replies.lock().unwrap().push_back(response);
    }

    fn observation(&self, revision: u64) -> Standing {
        let wall = crate::sandbox::funding::standing::wall_ms().unwrap();
        let mut response = standing(&self.owner, wall, wall + 90_000);
        response.standing_revision = Decimal(revision);
        response
    }

    pub(in crate::sandbox) async fn assert_restricted(&self, revision: u64) {
        let retained = self
            .authority
            .records
            .find_one(mongodb::bson::doc! {"_id": identity(&self.owner)})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(retained.standing_revision, Decimal(revision));
        assert_eq!(retained.reason_code, Some(Reason::BufferExceeded));
        assert!(!retained.allowed_actions.contains(&Action::ContinueCompute));
    }
}

impl Drop for ImageUpdateStanding {
    fn drop(&mut self) {
        self.server.abort();
    }
}
