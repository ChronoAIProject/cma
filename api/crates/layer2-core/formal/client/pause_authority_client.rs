use layer2_core::sandbox::store::pause_authority::*;

verus! {

pub fn check_pause_authority(lineage: PauseLineage<'_>, observed: PauseLineage<'_>, target: PauseTarget<'_>, runtime: PauseTarget<'_>) {
    let same = matches_pause_authority(lineage, observed, target, runtime);
    if same {
        assert(observed.original_fence == lineage.original_fence);
        assert(observed.deadline_ms == lineage.deadline_ms);
        assert(runtime.generation == target.generation);
        assert(runtime.boot@ == target.boot@);
    }
    let original = PauseLineage { sandbox: "sbx_a", operation: "pause", kind: 9, original_fence: 11, deadline_ms: 73 };
    let target = PauseTarget { runtime: "pod-a", boot: "boot-a", generation: 3, home: "home-a" };
    let replacement = PauseTarget { runtime: "pod-a", boot: "boot-b", generation: 3, home: "home-a" };
    proof { reveal_strlit("boot-a"); reveal_strlit("boot-b"); }
    let wrong_boot = matches_pause_authority(original, original, target, replacement);
    assert(!wrong_boot); // checks pause_authority_result with check_pause_authority in pause_authority_requires_the_original_boot_and_fence
    let exact = matches_pause_authority(original, original, target, target);
    assert(exact);
}

pub fn check_expired_pause_claim(incumbent: &str, next: &str, expiry: i64, now: i64) {
    let actual = expired_pause_claim(incumbent, next, expiry, now);
    proof {
        if actual is Reacquire {
            assert(now >= expiry && incumbent@ == next@);
        }
        if actual is TakeOver {
            assert(now >= expiry && incumbent@ != next@);
        }
        reveal_strlit("old");
        reveal_strlit("new");
    }
    let boundary = expired_pause_claim("same", "same", 15, 15);
    assert(boundary is Reacquire); // checks expired_pause_claim_result with check_expired_pause_claim in expired_pause_claim_selects_exact_expiry_and_successor_member
    let early = expired_pause_claim("old", "new", 15, 14);
    assert(early is Live);
    let takeover = expired_pause_claim("old", "new", 15, 15);
    assert(takeover is TakeOver);
}

} // verus!
