use cma_sandbox_ops::agent_lifecycle_custody::{
    lost_lifecycle_claims, take_over_lifecycle, LifecycleCustodyStore, LifecyclePlacement,
    LifecycleScope, LifecycleTakeoverClaim,
};
use layer2_core::StoreError;
use std::sync::{Arc, Mutex};

struct Placement {
    buckets: Vec<u16>,
    rank_zero: bool,
}

impl LifecyclePlacement for Placement {
    fn assigned_buckets(&self) -> &[u16] {
        &self.buckets
    }

    fn is_rank_zero(&self) -> bool {
        self.rank_zero
    }
}

fn scope(buckets: &[u16], rank_zero: bool, live_members: &[&str]) -> LifecycleScope {
    LifecycleScope {
        placement: Arc::new(Placement {
            buckets: buckets.to_vec(),
            rank_zero,
        }),
        live_members: live_members.iter().map(|name| (*name).into()).collect(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Claim {
    shard: Option<u16>,
    holder: String,
    fence: u64,
}

impl LifecycleTakeoverClaim for Claim {
    fn shard_and_holder(&self) -> (Option<u16>, &str) {
        (self.shard, &self.holder)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Call {
    Discover(Vec<String>, Vec<u16>, bool),
    TakeOver(Claim, String),
}

struct Store {
    calls: Mutex<Vec<Call>>,
    discovered: Claim,
}

#[async_trait::async_trait]
impl LifecycleCustodyStore for Store {
    type Claim = Claim;
    type Record = u64;

    async fn discover_lost_claims(
        &self,
        live_members: Vec<String>,
        buckets: &[u16],
        include_unsharded: bool,
    ) -> Result<Vec<Self::Claim>, StoreError> {
        let mut calls = self.calls.lock().unwrap();
        calls.push(Call::Discover(
            live_members,
            buckets.to_vec(),
            include_unsharded,
        ));
        if calls.len() == 1 {
            return Err(StoreError::Unavailable("first read failed".into()));
        }
        Ok(vec![self.discovered.clone()])
    }

    async fn take_over_verified_lifecycle(
        &self,
        claim: &Self::Claim,
        successor: &str,
    ) -> Result<Option<Self::Record>, StoreError> {
        self.calls
            .lock()
            .unwrap()
            .push(Call::TakeOver(claim.clone(), successor.into()));
        Ok(Some(claim.fence + 1))
    }
}

#[tokio::test(start_paused = true)]
async fn takeover_uses_current_placement_and_original_claim() {
    let claim = Claim {
        shard: Some(8),
        holder: "departed".into(),
        fence: 41,
    };
    let store = Store {
        calls: Mutex::new(Vec::new()),
        discovered: claim.clone(),
    };
    let observations =
        Mutex::new([scope(&[3], true, &["old"]), scope(&[8], false, &["new"])].into_iter());
    assert_eq!(
        lost_lifecycle_claims(&store, || observations.lock().unwrap().next())
            .await
            .unwrap(),
        vec![claim.clone()]
    );
    assert!(lost_lifecycle_claims(&store, || None)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        take_over_lifecycle(&store, None, &claim, "new")
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        take_over_lifecycle(&store, Some(scope(&[3], true, &[])), &claim, "new")
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        take_over_lifecycle(
            &store,
            Some(scope(&[8], false, &["departed"])),
            &claim,
            "new"
        )
        .await
        .unwrap(),
        None
    );
    assert_eq!(
        take_over_lifecycle(&store, Some(scope(&[8], false, &["new"])), &claim, "new")
            .await
            .unwrap(),
        Some(42)
    );
    assert_eq!(
        store.calls.into_inner().unwrap(),
        vec![
            Call::Discover(vec!["old".into()], vec![3], true),
            Call::Discover(vec!["new".into()], vec![8], false),
            Call::TakeOver(claim, "new".into()),
        ]
    );
}
