use cma_core_store::agent_connection_observations::{rules::*, Observations};
use layer2_core::{
    ids::{AgentId, SandboxId},
    sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError},
};
use mongodb::bson::{doc, RawDocumentBuf};
use std::time::Duration;

fn row(id: &str, sidecar: i64) -> RawDocumentBuf {
    RawDocumentBuf::try_from(&doc! {"_id": id, "revision": 1_i64, "sidecar": sidecar}).unwrap()
}

fn observe(cache: &Observations, row: &RawDocumentBuf) {
    let candidate = AgentConnectionRecoveryCandidate {
        agent_id: AgentId(row.get_str("_id").unwrap().into()),
        sandbox_id: SandboxId("sbx_test".into()),
        conversation_id: "conversation".into(),
        runtime_generation: 1,
        revision: 1,
        recovery_eligible: true,
        active_work: false,
        managed_guidance_revision: 1,
        managed_context_eligible: true,
    };
    let found = cache.resolve(row, || Ok(candidate.clone())).unwrap();
    assert_eq!(found, candidate);
}

#[tokio::test(start_paused = true)]
async fn a_kept_row_ages_out() {
    let cache = Observations::default();
    let kept = row("agt_a", 1);
    observe(&cache, &kept);
    tokio::time::advance(Duration::from_millis(29_999)).await;
    observe(&cache, &kept);
    assert_eq!(cache.counts(), (1, 1));
    // Reuse does not extend the age.
    tokio::time::advance(Duration::from_millis(1)).await;
    observe(&cache, &kept);
    assert_eq!(cache.counts(), (2, 1));
}

#[test]
fn a_changed_row_replaces_its_old_entry() {
    let cache = Observations::default();
    let (none, reserved) = cache.retained();
    assert_eq!((none, cache.counts()), (0, (0, 0)));
    observe(&cache, &row("agt_a", 1));
    let first = cache.retained();
    assert!(first.0 == 1 && first.1 > reserved);
    // The new row has the same size, so the old charge must be gone.
    observe(&cache, &row("agt_a", 2));
    assert_eq!((cache.retained(), cache.counts()), (first, (2, 0)));
    // A failed validation keeps neither the old row nor the new one.
    let failed = cache.resolve(&row("agt_a", 3), || Err(SandboxStoreError::Conflict));
    assert_eq!(failed, Err(SandboxStoreError::Conflict));
    assert_eq!((cache.retained(), cache.counts()), ((0, reserved), (3, 0)));
}

#[test]
fn an_incomplete_pass_empties_the_cache() {
    let cache = Observations::default();
    let empty = cache.retained();
    observe(&cache, &row("agt_a", 1));
    let kept = cache.retained();
    let mut complete = cache.pass();
    complete.complete = true;
    drop(complete);
    assert_eq!(cache.retained(), kept);
    drop(cache.pass());
    assert_eq!(cache.retained(), empty);
}

#[test]
fn only_a_small_named_row_is_kept() {
    assert_eq!(cache_use(Some(0), 0), CacheUse::Keep);
    assert_eq!(cache_use(Some(512), 256 * 1024), CacheUse::Keep);
    assert_eq!(cache_use(Some(512), 256 * 1024 + 1), CacheUse::Replace);
    assert_eq!(cache_use(Some(513), 1), CacheUse::Bypass);
    assert_eq!(cache_use(None, 1), CacheUse::Bypass);
}

#[test]
fn only_the_same_live_row_is_reused() {
    let reuse =
        |kept, row: &'static [u8]| observation_reusable(kept, row, |left, right| left == right);
    assert!(reuse(Some((1, b"row")), b"row"));
    assert!(!reuse(Some((0, b"row")), b"row"));
    assert!(!reuse(Some((1, b"old")), b"row"));
    assert!(!reuse(None, b"row"));
    assert!(entry_live(1) && !entry_live(0));
}

#[test]
fn a_full_cache_admits_nothing() {
    let size = EntrySize {
        row: 100,
        id: 10,
        agent: 10,
        sandbox: 20,
        conversation: 30,
    };
    assert_eq!(admitted_charge(0, 0, &size), Some(170));
    assert_eq!(admitted_charge(1023, MAX_BYTES - 170, &size), Some(170));
    assert_eq!(admitted_charge(1023, MAX_BYTES - 169, &size), None);
    assert_eq!(admitted_charge(1024, 0, &size), None);
    let huge = EntrySize {
        row: usize::MAX,
        ..size
    };
    assert_eq!(admitted_charge(0, 0, &huge), None);
}

#[test]
fn only_a_completed_pass_keeps_the_cache() {
    assert!(pass_clears(false) && !pass_clears(true));
}
