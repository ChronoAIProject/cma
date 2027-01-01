use cma_core_store::agent_receiver_pause::rules::*;
use cma_sandbox_domain::{lease::{LeaseObservation, MajorOpKind, OpExecPhase}, status::SandboxStatus};
use vstd::prelude::*;

verus! {

fn only_sixty_four_hexadecimal_digits_are_a_digest() {
    let full: &[u8] = &[b'a'; 64];
    let short: &[u8] = &[b'a'; 63];
    let damaged: &[u8] = &[b'g'; 64];
    let valid = full_digest(Some(full));
    let cut = full_digest(Some(short));
    let other = full_digest(Some(damaged));
    let missing = full_digest(None);
    proof { assert(damaged@[0] == b'g'); }
    assert(valid && !cut && !other && !missing); // checks receiver_pause_digest_rule with receiver_pause_client::only_sixty_four_hexadecimal_digits_are_a_digest in receiver_pause::a_revive_replaces_its_runtime_only_as_it_is_recorded
}

fn only_an_ended_replacement_has_a_kind() {
    proof { reveal_strlit("executing"); reveal_strlit("fencing_rollback"); }
    let digest: &[u8] = &[b'a'; 64];
    let lease = LeaseObservation { id: "operation", kind: MajorOpKind::ReviveSandbox, fence: 9, owner: "member", until_ms: 1, deadline_ms: 2, phase: OpExecPhase::Executing, origin: 8 };
    let end = StoredEnd { phase: Some("executing"), fence: Some(9), digest: Some(digest) };
    let revive = replacement_kind(&lease, &end);
    let update = replacement_kind(&LeaseObservation { kind: MajorOpKind::UpdateSandboxImage, ..lease }, &end);
    let pause = replacement_kind(&LeaseObservation { kind: MajorOpKind::PauseSandbox, ..lease }, &end);
    let fencing = replacement_kind(&LeaseObservation { phase: OpExecPhase::FencingRollback, ..lease }, &end);
    let phase = replacement_kind(&lease, &StoredEnd { phase: Some("fencing_rollback"), ..end });
    let earlier = replacement_kind(&lease, &StoredEnd { fence: Some(8), ..end });
    let bare = replacement_kind(&lease, &StoredEnd { digest: None, ..end });
    assert(revive == Some(Replacement::Revive) && update == Some(Replacement::ImageUpdate) && pause is None && fencing is None && phase is None && earlier is None && bare is None); // checks receiver_pause_replacement_rule with receiver_pause_client::only_an_ended_replacement_has_a_kind in receiver_pause::a_revive_replaces_its_runtime_only_as_it_is_recorded
}

fn only_a_later_start_of_the_same_runtime_is_a_successor() {
    proof { reveal_strlit("runtime"); reveal_strlit("other"); reveal_strlit("image"); reveal_strlit("boot"); reveal_strlit("later"); reveal_strlit(""); }
    let original = BoundRuntime { runtime: "runtime", version: "image", generation: Some(2), boot: Some("boot") };
    let successor = BoundRuntime { generation: Some(3), boot: Some("later"), ..original };
    let replaced = runtime_replaced(&original, &successor, 3);
    let same_boot = runtime_replaced(&original, &BoundRuntime { boot: Some("boot"), ..successor }, 3);
    let no_boot = runtime_replaced(&original, &BoundRuntime { boot: Some(""), ..successor }, 3);
    let same_start = runtime_replaced(&original, &BoundRuntime { generation: Some(2), ..successor }, 2);
    let older = runtime_replaced(&original, &successor, 4);
    let unset = runtime_replaced(&BoundRuntime { generation: Some(0), ..original }, &successor, 3);
    let other = runtime_replaced(&original, &BoundRuntime { runtime: "other", ..successor }, 3);
    assert(replaced && !same_boot && !no_boot && !same_start && !older && !unset && !other); // checks receiver_pause_successor_rule with receiver_pause_client::only_a_later_start_of_the_same_runtime_is_a_successor in receiver_pause::a_revive_replaces_its_runtime_only_as_it_is_recorded
}

fn a_revive_counts_only_with_its_own_records() {
    proof { reveal_strlit("operation"); reveal_strlit("runtime"); reveal_strlit("image"); reveal_strlit("boot"); reveal_strlit("other"); }
    let digest: &[u8] = &[b'a'; 64];
    let lease = LeaseObservation { id: "operation", kind: MajorOpKind::ReviveSandbox, fence: 9, owner: "member", until_ms: 1, deadline_ms: 2, phase: OpExecPhase::Executing, origin: 8 };
    let successor = BoundRuntime { runtime: "runtime", version: "image", generation: Some(3), boot: Some("boot") };
    let stored = StoredRevive { operation: Some("operation"), fence: Some(9), version: "image", runtime: Some("runtime"), boot: Some("boot"), payload: Some(digest), receipt: Some(digest) };
    let recorded = revive_recorded(&lease, &stored, &successor);
    let operation = revive_recorded(&lease, &StoredRevive { operation: Some("other"), ..stored }, &successor);
    let fence = revive_recorded(&lease, &StoredRevive { fence: Some(8), ..stored }, &successor);
    let version = revive_recorded(&lease, &StoredRevive { version: "other", ..stored }, &successor);
    let runtime = revive_recorded(&lease, &StoredRevive { runtime: Some("other"), ..stored }, &successor);
    let boot = revive_recorded(&lease, &StoredRevive { boot: Some("other"), ..stored }, &successor);
    let payload = revive_recorded(&lease, &StoredRevive { payload: None, ..stored }, &successor);
    let receipt = revive_recorded(&lease, &StoredRevive { receipt: None, ..stored }, &successor);
    assert(recorded && !operation && !fence && !version && !runtime && !boot && !payload && !receipt); // checks receiver_pause_revive_rule with receiver_pause_client::a_revive_counts_only_with_its_own_records in receiver_pause::a_revive_replaces_its_runtime_only_as_it_is_recorded
}

fn an_image_update_counts_only_with_its_target_and_result() {
    proof {
        reveal_strlit("operation"); reveal_strlit("request"); reveal_strlit("runtime"); reveal_strlit("image");
        reveal_strlit("before"); reveal_strlit("boot"); reveal_strlit("other");
    }
    let digest: &[u8] = &[b'a'; 64];
    let lease = LeaseObservation { id: "operation", kind: MajorOpKind::UpdateSandboxImage, fence: 9, owner: "member", until_ms: 1, deadline_ms: 2, phase: OpExecPhase::Executing, origin: 8 };
    let successor = BoundRuntime { runtime: "runtime", version: "image", generation: Some(3), boot: Some("boot") };
    let target = UpdateTarget { operation: "operation", request: "request", origin: 8, generation: 3, image: "image", original: "before" };
    let result = UpdateResult { operation: Some("operation"), request: Some("request"), origin: Some(8), fence: Some(9), generation: Some(3), runtime: Some("runtime"), boot: Some("boot"), actual: Some("image"), target: Some("image"), original: Some("before"), rollback: Some(false), receipt: Some(digest) };
    let recorded = update_recorded(&lease, &target, &result, &successor);
    let operation = update_recorded(&lease, &UpdateTarget { operation: "other", ..target }, &result, &successor);
    let origin = update_recorded(&lease, &UpdateTarget { origin: 7, ..target }, &result, &successor);
    let generation = update_recorded(&lease, &UpdateTarget { generation: 4, ..target }, &result, &successor);
    let request = update_recorded(&lease, &target, &UpdateResult { request: Some("other"), ..result }, &successor);
    let fence = update_recorded(&lease, &target, &UpdateResult { fence: Some(8), ..result }, &successor);
    let boot = update_recorded(&lease, &target, &UpdateResult { boot: Some("other"), ..result }, &successor);
    let actual = update_recorded(&lease, &target, &UpdateResult { actual: Some("before"), ..result }, &successor);
    let original = update_recorded(&lease, &target, &UpdateResult { original: Some("other"), ..result }, &successor);
    let rollback = update_recorded(&lease, &target, &UpdateResult { rollback: Some(true), ..result }, &successor);
    let receipt = update_recorded(&lease, &target, &UpdateResult { receipt: None, ..result }, &successor);
    assert(recorded && !operation && !origin && !generation && !request && !fence && !boot && !actual && !original && !rollback && !receipt); // checks receiver_pause_update_rule with receiver_pause_client::an_image_update_counts_only_with_its_target_and_result in receiver_pause::an_image_update_replaces_its_runtime_only_as_it_is_recorded
}

fn only_an_active_or_retiring_sandbox_has_a_replacement() {
    let active = replacement_holder(SandboxStatus::Active);
    let retiring = replacement_holder(SandboxStatus::Retiring);
    let paused = replacement_holder(SandboxStatus::Paused);
    let retired = replacement_holder(SandboxStatus::Retired);
    assert(active == Some(ReplacementHolder::Current) && retiring == Some(ReplacementHolder::Sealed) && paused is None && retired is None); // checks receiver_pause_active_rule with receiver_pause_client::only_an_active_or_retiring_sandbox_has_a_replacement in receiver_pause::each_status_names_its_holder
}

fn only_a_paused_or_retiring_sandbox_has_a_pause() {
    let paused = pause_holder(SandboxStatus::Paused, MajorOpKind::PauseSandbox);
    let revive = pause_holder(SandboxStatus::Paused, MajorOpKind::ReviveSandbox);
    let retiring = pause_holder(SandboxStatus::Retiring, MajorOpKind::ReviveSandbox);
    let active = pause_holder(SandboxStatus::Active, MajorOpKind::PauseSandbox);
    let retired = pause_holder(SandboxStatus::Retired, MajorOpKind::RetireSandbox);
    assert(paused == Some(PauseHolder::Current) && revive == Some(PauseHolder::FailedRevive) && retiring == Some(PauseHolder::Sealed) && active is None && retired is None); // checks receiver_pause_paused_rule with receiver_pause_client::only_a_paused_or_retiring_sandbox_has_a_pause in receiver_pause::each_status_names_its_holder
}

fn a_retirement_proves_only_the_operation_before_it() {
    proof { reveal_strlit("pause"); reveal_strlit("retire"); reveal_strlit("other"); }
    let ended = SealedOperation { operation: "pause", fence: 8, retire_operation: "retire", retire_fence: 9 };
    let sealed = sealed_before(&ended, "retire", 9);
    let other = sealed_before(&ended, "other", 9);
    let later = sealed_before(&ended, "retire", 10);
    let itself = sealed_before(&SealedOperation { operation: "retire", ..ended }, "retire", 9);
    let same_fence = sealed_before(&SealedOperation { fence: 9, ..ended }, "retire", 9);
    assert(sealed && !other && !later && !itself && !same_fence); // checks receiver_pause_seal_rule with receiver_pause_client::a_retirement_proves_only_the_operation_before_it in receiver_pause::a_retirement_keeps_the_operation_before_it
}

fn a_sealed_pause_keeps_its_exact_end() {
    proof { reveal_strlit("pause"); reveal_strlit("retire"); reveal_strlit(""); }
    let (first, second): (&[u8], &[u8]) = (&[1u8, 2], &[1u8, 3]);
    proof { assert(first@[1] != second@[1]); }
    let pause = SealedOperation { operation: "pause", fence: 8, retire_operation: "retire", retire_fence: 9 };
    let end = PauseEnd { fence: 8, digest: first, receipt: first };
    let sealed = pause_sealed(&pause, &end, &end, "retire", 9);
    let unnamed = pause_sealed(&SealedOperation { operation: "", ..pause }, &end, &end, "retire", 9);
    let fence = pause_sealed(&pause, &end, &PauseEnd { fence: 7, ..end }, "retire", 9);
    let digest = pause_sealed(&pause, &end, &PauseEnd { digest: second, ..end }, "retire", 9);
    let receipt = pause_sealed(&pause, &end, &PauseEnd { receipt: second, ..end }, "retire", 9);
    let retired = pause_sealed(&pause, &end, &end, "pause", 9);
    assert(sealed && !unnamed && !fence && !digest && !receipt && !retired); // checks receiver_pause_end_rule with receiver_pause_client::a_sealed_pause_keeps_its_exact_end in receiver_pause::a_retirement_keeps_the_operation_before_it
}

fn a_failed_revive_names_its_cause_only_at_its_end() {
    proof {
        reveal_strlit("fencing_rollback"); reveal_strlit("executing"); reveal_strlit("deadline"); reveal_strlit("effect_refused");
        reveal_strlit("sandbox_revive_timeout"); reveal_strlit("runtime_unavailable"); reveal_strlit("other");
    }
    let digest: &[u8] = &[b'a'; 64];
    let lease = LeaseObservation { id: "operation", kind: MajorOpKind::ReviveSandbox, fence: 9, owner: "member", until_ms: 1, deadline_ms: 2, phase: OpExecPhase::FencingRollback, origin: 8 };
    let end = StoredEnd { phase: Some("fencing_rollback"), fence: Some(9), digest: Some(digest) };
    let paused = SandboxStatus::Paused;
    let deadline = revive_failure(&lease, paused, false, &end, Some("deadline"));
    let refused = revive_failure(&lease, paused, false, &end, Some("effect_refused"));
    let other = revive_failure(&lease, paused, false, &end, Some("other"));
    let unnamed = revive_failure(&lease, paused, false, &end, None);
    let running = revive_failure(&lease, paused, true, &end, Some("deadline"));
    let active = revive_failure(&lease, SandboxStatus::Active, false, &end, Some("deadline"));
    let executing = revive_failure(&lease, paused, false, &StoredEnd { phase: Some("executing"), ..end }, Some("deadline"));
    let earlier = revive_failure(&lease, paused, false, &StoredEnd { fence: Some(8), ..end }, Some("deadline"));
    let bare = revive_failure(&lease, paused, false, &StoredEnd { digest: None, ..end }, Some("deadline"));
    assert(deadline is Some && (deadline->0).0 == 9 && (deadline->0).1@ == "sandbox_revive_timeout"@ && refused is Some && (refused->0).0 == 9 && (refused->0).1@ == "runtime_unavailable"@ && other is None && unnamed is None && running is None && active is None && executing is None && earlier is None && bare is None); // checks receiver_pause_failure_rule with receiver_pause_client::a_failed_revive_names_its_cause_only_at_its_end in receiver_pause::a_failed_revive_stops_only_its_own_runtime
}

fn a_failed_revive_stops_only_the_source_of_the_home() {
    proof { reveal_strlit("runtime"); reveal_strlit("image"); reveal_strlit("other"); }
    let suspended = BoundRuntime { runtime: "runtime", version: "image", generation: Some(4), boot: None };
    let stopped = rolled_back_generation(&suspended, "runtime", Some("image"), 4, 4);
    let runtime = rolled_back_generation(&suspended, "other", Some("image"), 4, 4);
    let image = rolled_back_generation(&suspended, "runtime", Some("other"), 4, 4);
    let home = rolled_back_generation(&suspended, "runtime", Some("image"), 3, 4);
    let bounded = rolled_back_generation(&suspended, "runtime", Some("image"), 4, 3);
    let unset = rolled_back_generation(&BoundRuntime { generation: Some(0), ..suspended }, "runtime", Some("image"), 0, 4);
    assert(stopped == Some(4u64) && runtime is None && image is None && home is None && bounded is None && unset is None); // checks receiver_pause_rollback_rule with receiver_pause_client::a_failed_revive_stops_only_the_source_of_the_home in receiver_pause::a_failed_revive_stops_only_its_own_runtime
}

fn a_pause_is_stored_only_with_its_receipt() {
    proof { reveal_strlit("executing"); reveal_strlit("runtime"); reveal_strlit("image"); reveal_strlit("boot"); reveal_strlit("other"); }
    let digest: &[u8] = &[b'a'; 64];
    let other: &[u8] = &[b'b'; 64];
    proof { assert(digest@[0] != other@[0]); }
    let end = StoredEnd { phase: Some("executing"), fence: Some(9), digest: Some(digest) };
    let binding = BoundRuntime { runtime: "runtime", version: "image", generation: Some(3), boot: Some("boot") };
    let suspended = ReceiptBinding { binding, receipt: Some(digest) };
    let paused = pause_recorded(&end, false, &suspended, "runtime", "boot", Some(digest));
    let running = pause_recorded(&end, true, &suspended, "runtime", "boot", Some(digest));
    let phase = pause_recorded(&StoredEnd { phase: None, ..end }, false, &suspended, "runtime", "boot", Some(digest));
    let runtime = pause_recorded(&end, false, &suspended, "other", "boot", Some(digest));
    let boot = pause_recorded(&end, false, &suspended, "runtime", "other", Some(digest));
    let receipt = pause_recorded(&end, false, &suspended, "runtime", "boot", Some(other));
    let unhashed = pause_recorded(&end, false, &ReceiptBinding { receipt: None, ..suspended }, "runtime", "boot", Some(digest));
    let unfenced = pause_recorded(&StoredEnd { fence: None, ..end }, false, &suspended, "runtime", "boot", Some(digest));
    let bare = pause_recorded(&StoredEnd { digest: None, ..end }, false, &suspended, "runtime", "boot", Some(digest));
    assert(paused && !running && !phase && !runtime && !boot && !receipt && !unhashed && !unfenced && !bare); // checks receiver_pause_stored_rule with receiver_pause_client::a_pause_is_stored_only_with_its_receipt in receiver_pause::a_pause_is_proved_by_its_receipt
}

fn only_the_lease_of_the_pause_holds_it() {
    proof { reveal_strlit("operation"); reveal_strlit("other"); reveal_strlit(""); }
    let lease = LeaseObservation { id: "operation", kind: MajorOpKind::PauseSandbox, fence: 9, owner: "member", until_ms: 1, deadline_ms: 2, phase: OpExecPhase::Executing, origin: 8 };
    let held = pause_held(&lease, "operation", 9);
    let other = pause_held(&lease, "other", 9);
    let fence = pause_held(&lease, "operation", 8);
    let kind = pause_held(&LeaseObservation { kind: MajorOpKind::ReviveSandbox, ..lease }, "operation", 9);
    let phase = pause_held(&LeaseObservation { phase: OpExecPhase::FencingRollback, ..lease }, "operation", 9);
    let unnamed = pause_held(&LeaseObservation { id: "", ..lease }, "", 9);
    assert(held && !other && !fence && !kind && !phase && !unnamed); // checks receiver_pause_lease_rule with receiver_pause_client::only_the_lease_of_the_pause_holds_it in receiver_pause::a_revive_follows_only_the_pause_that_it_names
}

fn a_pause_stops_only_its_own_runtime() {
    proof { reveal_strlit("runtime"); reveal_strlit("image"); reveal_strlit("other"); }
    let binding = BoundRuntime { runtime: "runtime", version: "image", generation: Some(3), boot: None };
    let stopped = paused_generation(&binding, "runtime");
    let other = paused_generation(&binding, "other");
    let unset = paused_generation(&BoundRuntime { generation: Some(0), ..binding }, "runtime");
    let unnamed = paused_generation(&BoundRuntime { generation: None, ..binding }, "runtime");
    assert(stopped == Some(3u64) && other is None && unset is None && unnamed is None); // checks receiver_pause_generation_rule with receiver_pause_client::a_pause_stops_only_its_own_runtime in receiver_pause::a_pause_is_proved_by_its_receipt
}

fn only_a_numbered_start_with_a_boot_is_a_start() {
    proof { reveal_strlit("runtime"); reveal_strlit("image"); reveal_strlit("boot"); reveal_strlit(""); }
    let binding = BoundRuntime { runtime: "runtime", version: "image", generation: Some(3), boot: Some("boot") };
    let started = started_runtime(&binding);
    let unset = started_runtime(&BoundRuntime { generation: Some(0), ..binding });
    let unnamed = started_runtime(&BoundRuntime { boot: Some(""), ..binding });
    let absent = started_runtime(&BoundRuntime { boot: None, ..binding });
    assert(started is Some && (started->0).0 == 3 && (started->0).1@ == "boot"@ && unset is None && unnamed is None && absent is None); // checks receiver_pause_start_rule with receiver_pause_client::only_a_numbered_start_with_a_boot_is_a_start in receiver_pause::a_revive_follows_only_the_pause_that_it_names
}

fn a_pause_names_only_the_binding_of_its_receipt() {
    proof { reveal_strlit("runtime"); reveal_strlit("image"); reveal_strlit("boot"); reveal_strlit("other"); }
    let (first, second): (&[u8], &[u8]) = (&[1u8, 2], &[1u8, 3]);
    proof { assert(first@[1] != second@[1]); }
    let binding = BoundRuntime { runtime: "runtime", version: "image", generation: Some(3), boot: Some("boot") };
    let bound = ReceiptBinding { binding, receipt: Some(first) };
    let named = pause_names(3, "boot", first, &bound);
    let generation = pause_names(4, "boot", first, &bound);
    let boot = pause_names(3, "other", first, &bound);
    let receipt = pause_names(3, "boot", second, &bound);
    let unhashed = pause_names(3, "boot", first, &ReceiptBinding { receipt: None, ..bound });
    assert(named && !generation && !boot && !receipt && !unhashed); // checks receiver_pause_binding_rule with receiver_pause_client::a_pause_names_only_the_binding_of_its_receipt in receiver_pause::a_revive_follows_only_the_pause_that_it_names
}

fn a_later_start_needs_the_kept_binding() {
    proof { reveal_strlit("runtime"); reveal_strlit("image"); reveal_strlit("boot"); reveal_strlit("later"); reveal_strlit("other"); }
    let (first, second): (&[u8], &[u8]) = (&[1u8, 2], &[1u8, 3]);
    proof { assert(first@[1] != second@[1]); }
    let old = BoundRuntime { runtime: "runtime", version: "image", generation: Some(3), boot: Some("boot") };
    let new = BoundRuntime { generation: Some(4), boot: Some("later"), ..old };
    let kept = ReceiptBinding { binding: old, receipt: Some(first) };
    let later = ReceiptBinding { binding: new, receipt: Some(second) };
    let suspended = stopped_binding(3, "boot", first, &kept, None);
    let restarted = stopped_binding(3, "boot", first, &later, Some(&kept));
    let forgotten = stopped_binding(3, "boot", first, &later, None);
    let elsewhere = ReceiptBinding { binding: BoundRuntime { runtime: "other", ..new }, receipt: Some(second) };
    let moved = stopped_binding(3, "boot", first, &elsewhere, Some(&kept));
    let same_start = ReceiptBinding { binding: BoundRuntime { generation: Some(3), ..new }, receipt: Some(second) };
    let changed = stopped_binding(3, "boot", first, &same_start, Some(&kept));
    assert(suspended == Some(StoppedBinding::Suspended) && restarted == Some(StoppedBinding::Kept) && forgotten is None && moved is None && changed is None); // checks receiver_pause_stopped_rule with receiver_pause_client::a_later_start_needs_the_kept_binding in receiver_pause::a_revive_follows_only_the_pause_that_it_names
}

fn a_pause_comes_before_another_named_revive() {
    proof { reveal_strlit("pause"); reveal_strlit("revive"); reveal_strlit(""); }
    let digest: &[u8] = &[b'a'; 64];
    let short: &[u8] = &[b'a'; 63];
    let end = PauseEnd { fence: 8, digest, receipt: digest };
    let earlier = pause_precedes("pause", &end, "revive", 9);
    let itself = pause_precedes("pause", &end, "pause", 9);
    let unnamed = pause_precedes("", &end, "revive", 9);
    let nobody = pause_precedes("pause", &end, "", 9);
    let same_fence = pause_precedes("pause", &end, "revive", 8);
    let unset = pause_precedes("pause", &PauseEnd { fence: 0, ..end }, "revive", 9);
    let cut = pause_precedes("pause", &PauseEnd { digest: short, ..end }, "revive", 9);
    let receipt = pause_precedes("pause", &PauseEnd { receipt: short, ..end }, "revive", 9);
    assert(earlier && !itself && !unnamed && !nobody && !same_fence && !unset && !cut && !receipt); // checks receiver_pause_order_rule with receiver_pause_client::a_pause_comes_before_another_named_revive in receiver_pause::a_revive_follows_only_the_pause_that_it_names
}

fn a_predecessor_keeps_the_same_home() {
    proof { reveal_strlit("sandbox"); reveal_strlit("home"); reveal_strlit("other"); }
    let digest: &[u8] = &[b'a'; 64];
    let short: &[u8] = &[b'a'; 63];
    let end = PauseEnd { fence: 8, digest, receipt: digest };
    let pause = PausedHome { sandbox: "sandbox", home: "home" };
    let stopped = Some(StoppedBinding::Kept);
    let same = pause_kept(&end, &pause, "sandbox", Some("home"), stopped);
    let sandbox = pause_kept(&end, &pause, "other", Some("home"), stopped);
    let home = pause_kept(&end, &pause, "sandbox", Some("other"), stopped);
    let homeless = pause_kept(&end, &pause, "sandbox", None, stopped);
    let unknown = pause_kept(&end, &pause, "sandbox", Some("home"), None);
    let cut = pause_kept(&PauseEnd { digest: short, ..end }, &pause, "sandbox", Some("home"), stopped);
    assert(same && !sandbox && !home && !homeless && !unknown && !cut); // checks receiver_pause_predecessor_rule with receiver_pause_client::a_predecessor_keeps_the_same_home in receiver_pause::a_revive_follows_only_the_pause_that_it_names
}

fn a_stop_covers_no_later_generation() {
    let covered = covered_generation(Some(3), 2);
    let same = covered_generation(Some(3), 3);
    let later = covered_generation(Some(3), 4);
    let unset = covered_generation(Some(3), 0);
    let running = covered_generation(None, 2);
    assert(covered == Some(3u64) && same == Some(3u64) && later is None && unset is None && running is None); // checks receiver_pause_cover_rule with receiver_pause_client::a_stop_covers_no_later_generation in receiver_pause::a_stop_reports_every_end_of_a_generation
}

fn a_binding_covers_only_its_own_runtime() {
    proof { reveal_strlit("runtime"); reveal_strlit("image"); reveal_strlit("other"); }
    let binding = BoundRuntime { runtime: "runtime", version: "image", generation: Some(3), boot: None };
    let covers = binding_covers(Some(binding), "runtime", 2);
    let other = binding_covers(Some(binding), "other", 2);
    let later = binding_covers(Some(binding), "runtime", 4);
    let absent = binding_covers(None, "runtime", 2);
    assert(covers && !other && !later && !absent); // checks receiver_pause_reach_rule with receiver_pause_client::a_binding_covers_only_its_own_runtime in receiver_pause::a_revive_replaces_its_runtime_only_as_it_is_recorded
}

fn a_retirement_ends_only_what_it_knows_or_cannot_name() {
    proof { reveal_strlit("runtime"); reveal_strlit("image"); reveal_strlit("native"); reveal_strlit("other"); }
    let binding = BoundRuntime { runtime: "runtime", version: "image", generation: Some(3), boot: None };
    let retiring = RetiredParent { status: SandboxStatus::Retiring, sealed: true, high_water: 3, runtime: Some(binding), suspended: None };
    let suspended = RetiredParent { runtime: None, suspended: Some(binding), ..retiring };
    let empty = RetiredParent { runtime: None, status: SandboxStatus::Retired, ..retiring };
    let (none, homes): (&[Option<&str>], &[Option<&str>]) = (&[], &[None, Some("native")]);
    proof { assert(homes@[1] is Some); }
    let known = runtime_retired(&retiring, none, "runtime", 2);
    let paused = runtime_retired(&suspended, none, "runtime", 2);
    let native = runtime_retired(&empty, homes, "native", 2);
    let unnamed = runtime_retired(&empty, none, "other", 2);
    let elsewhere = runtime_retired(&empty, homes, "other", 2);
    let unfinished = runtime_retired(&RetiredParent { status: SandboxStatus::Retiring, ..empty }, none, "other", 2);
    let unsealed = runtime_retired(&RetiredParent { sealed: false, ..retiring }, none, "runtime", 2);
    let active = runtime_retired(&RetiredParent { status: SandboxStatus::Active, ..retiring }, none, "runtime", 2);
    let later = runtime_retired(&empty, none, "other", 4);
    let unset = runtime_retired(&retiring, none, "runtime", 0);
    proof {
        assert(names_runtime(homes@[1], "native"));
    }
    assert(known && paused && native && unnamed && !elsewhere && !unfinished && !unsealed && !active && !later && !unset); // checks receiver_pause_retired_rule with receiver_pause_client::a_retirement_ends_only_what_it_knows_or_cannot_name in receiver_pause::a_retirement_ends_only_the_runtimes_that_it_can_name
}

spec fn names_runtime(home: Option<&str>, runtime: &str) -> bool {
    cma_core_store::agent_control_lineage::rules::lineage_text_rule(home, runtime, true)
}

fn a_pause_comes_before_a_revive_with_its_home_and_its_lease() {
    proof { reveal_strlit("sandbox"); reveal_strlit("home"); reveal_strlit("other"); reveal_strlit("operation"); }
    let digest: &[u8] = &[b'a'; 64];
    let end = PauseEnd { fence: 9, digest, receipt: digest };
    let pause = PausedHome { sandbox: "sandbox", home: "home" };
    let stopped = Some(StoppedBinding::Kept);
    let lease = LeaseObservation { id: "operation", kind: MajorOpKind::PauseSandbox, fence: 9, owner: "member", until_ms: 1, deadline_ms: 2, phase: OpExecPhase::Executing, origin: 8 };
    let both = pause_before(&end, &pause, "sandbox", Some("home"), stopped, &lease, "operation");
    let home = pause_before(&end, &pause, "sandbox", Some("other"), stopped, &lease, "operation");
    let named = pause_before(&end, &pause, "sandbox", Some("home"), stopped, &lease, "other");
    let fence = pause_before(&PauseEnd { fence: 8, ..end }, &pause, "sandbox", Some("home"), stopped, &lease, "operation");
    assert(both && !home && !named && !fence); // checks receiver_pause_before_rule with receiver_pause_client::a_pause_comes_before_a_revive_with_its_home_and_its_lease in receiver_pause::a_revive_follows_only_the_pause_that_it_names
}

fn a_revive_follows_the_lease_and_the_binding_of_its_pause() {
    proof { reveal_strlit("operation"); reveal_strlit("other"); reveal_strlit("runtime"); reveal_strlit("image"); reveal_strlit("boot"); }
    let lease = LeaseObservation { id: "operation", kind: MajorOpKind::PauseSandbox, fence: 9, owner: "member", until_ms: 1, deadline_ms: 2, phase: OpExecPhase::Executing, origin: 8 };
    let digest: &[u8] = &[1u8, 2];
    let binding = BoundRuntime { runtime: "runtime", version: "image", generation: Some(3), boot: Some("boot") };
    let bound = ReceiptBinding { binding, receipt: Some(digest) };
    let ended = pause_ended(&lease, "operation", 9, 3, "boot", digest, &bound);
    let operation = pause_ended(&lease, "other", 9, 3, "boot", digest, &bound);
    let replaced = pause_ended(&lease, "operation", 9, 4, "boot", digest, &bound);
    let swapped = pause_ended(&lease, "operation", 3, 9, "boot", digest, &bound);
    assert(ended && !operation && !replaced && !swapped); // checks receiver_pause_ended_rule with receiver_pause_client::a_revive_follows_the_lease_and_the_binding_of_its_pause in receiver_pause::a_revive_follows_the_lease_and_the_binding_of_its_pause
}

}
