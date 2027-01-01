use super::*;

#[test]
fn permission_refusal_and_last_replay_owner_preserve_aggregate_accounting() {
    let root = IngressBudget::new(PROCESS_BYTES);
    let component = Arc::new(Semaphore::new(PROCESS_BYTES));
    let mut state = PermissionState::with_test_budget(component.clone(), 4, Some(root.clone())).unwrap();
    let after_table = root.available_bytes();
    assert!(after_table < PROCESS_BYTES);
    let external = Arc::new(Semaphore::new(PROCESS_BYTES));
    let held = IngressReservation::try_acquire(&external, Some(&root), after_table).unwrap();
    assert!(record(&mut state, 1).is_err());
    assert!(!state.has_entries());
    assert_eq!(component.available_permits(), after_table);
    drop(held);
    let entry = record(&mut state, 1).unwrap();
    entry.select(PermissionDecision::Allow);
    drop(state);
    assert!(root.available_bytes() < PROCESS_BYTES);
    assert!(entry.answer().is_some());
    let last = entry.clone();
    drop(entry);
    assert!(root.available_bytes() < PROCESS_BYTES);
    drop(last);
    assert_eq!(root.available_bytes(), PROCESS_BYTES);
    assert_eq!(component.available_permits(), PROCESS_BYTES);
}

fn option() -> PermissionOption {
    PermissionOption::new("allow", "Allow", PermissionOptionKind::AllowOnce)
}

fn record(state: &mut PermissionState, id: u64) -> Result<Arc<Entry>> {
    state.remember(
        &format!("{id:064x}"),
        &serde_json::json!(id),
        &[option()],
        false,
    )
}

#[test]
fn full_table_keeps_existing_answers_and_refuses_new_records() {
    let budget = Arc::new(Semaphore::new(PROCESS_BYTES));
    let mut state = PermissionState::with_test_budget(budget.clone(), 2, None).unwrap();
    let first = record(&mut state, 1).unwrap();
    first.select(PermissionDecision::Allow);
    record(&mut state, 2).unwrap();
    let remaining = budget.available_permits();
    assert!(matches!(
        record(&mut state, 3),
        Err(AdapterError::Unavailable(_))
    ));
    assert_eq!(budget.available_permits(), remaining);
    let replay = record(&mut state, 1).unwrap();
    replay.select(PermissionDecision::Deny);
    assert!(Arc::ptr_eq(&first, &replay));
    assert_eq!(
        replay.answer().unwrap()["result"]["outcome"]["optionId"],
        "allow"
    );
}

#[test]
fn final_inflight_owner_retains_storage_after_table_drop() {
    let budget = Arc::new(Semaphore::new(PROCESS_BYTES));
    let mut state = PermissionState::with_test_budget(budget.clone(), 2, None).unwrap();
    let held = record(&mut state, 1).unwrap();
    let replay = held.clone();
    drop(state);
    assert!(budget.available_permits() < PROCESS_BYTES);
    let remaining = budget.available_permits();
    drop(held);
    assert_eq!(budget.available_permits(), remaining);
    drop(replay);
    assert_eq!(budget.available_permits(), PROCESS_BYTES);
}

#[test]
fn simultaneous_attachments_share_capacity_and_recover_after_drop() {
    let budget = Arc::new(Semaphore::new(4096));
    let mut first = PermissionState::with_test_budget(budget.clone(), 4, None).unwrap();
    let mut second = PermissionState::with_test_budget(budget.clone(), 4, None).unwrap();
    let held = record(&mut first, 1).unwrap();
    let spare = budget
        .clone()
        .try_acquire_many_owned(budget.available_permits() as u32)
        .unwrap();
    assert!(matches!(
        record(&mut second, 2),
        Err(AdapterError::Unavailable(_))
    ));
    assert!(Arc::ptr_eq(&held, &record(&mut first, 1).unwrap()));
    drop(first);
    let freed_table = budget
        .clone()
        .try_acquire_many_owned(budget.available_permits() as u32)
        .unwrap();
    assert!(
        record(&mut second, 2).is_err(),
        "in-flight owner still holds entry capacity"
    );
    drop(held);
    record(&mut second, 2).unwrap();
    drop(second);
    drop(spare);
    drop(freed_table);
    assert_eq!(budget.available_permits(), 4096);
}

#[test]
fn oversized_shapes_fail_without_spending_retention_capacity() {
    let budget = Arc::new(Semaphore::new(PROCESS_BYTES));
    let mut state = PermissionState::with_test_budget(budget.clone(), 4, None).unwrap();
    let initial = budget.available_permits();
    let id = "a".repeat(64);
    for choices in [
        vec![option(); MAX_OPTIONS + 1],
        vec![PermissionOption::new(
            "x".repeat(MAX_OPTION_BYTES + 1),
            "name",
            PermissionOptionKind::AllowOnce,
        )],
    ] {
        assert!(matches!(validate(&choices), Err(AdapterError::Rejected(_))));
        assert!(matches!(
            state.remember(&id, &serde_json::json!(1), &choices, false),
            Err(AdapterError::Rejected(_))
        ));
        assert_eq!(budget.available_permits(), initial);
    }
    let choices = vec![
        PermissionOption::new(
            "x".repeat(MAX_OPTION_BYTES),
            "name",
            PermissionOptionKind::AllowOnce
        );
        MAX_OPTIONS
    ];
    state
        .remember(&id, &serde_json::json!(1), &choices, false)
        .unwrap();
    assert!(budget.available_permits() < initial);
}

#[test]
fn names_and_metadata_are_not_retained_by_compact_permissions() {
    let plain = option();
    let mut rich = serde_json::to_value(&plain).unwrap();
    rich["name"] = serde_json::json!("description".repeat(10000));
    rich["_meta"] = serde_json::json!({"large":"metadata".repeat(10000)});
    let rich: PermissionOption = serde_json::from_value(rich).unwrap();
    let budget = Arc::new(Semaphore::new(PROCESS_BYTES));
    let mut state = PermissionState::with_test_budget(budget.clone(), 2, None).unwrap();
    let initial = budget.available_permits();
    let first = state
        .remember(
            &format!("{:064x}", 1),
            &serde_json::json!(1),
            &[plain],
            false,
        )
        .unwrap();
    let first_bytes = initial - budget.available_permits();
    let next = budget.available_permits();
    let second = state
        .remember(
            &format!("{:064x}", 2),
            &serde_json::json!(2),
            &[rich],
            false,
        )
        .unwrap();
    assert_eq!(first_bytes, next - budget.available_permits());
    assert!(first.answer().is_none());
    second.select(PermissionDecision::Abort);
    second.select(PermissionDecision::Allow);
    assert_eq!(
        second.answer().unwrap()["result"]["outcome"]["outcome"],
        "cancelled"
    );
}

#[test]
fn turn_scope_preserves_uncertain_retries_without_reusing_prior_permission() {
    let budget = Arc::new(Semaphore::new(PROCESS_BYTES));
    let mut state = PermissionState::with_test_budget(budget.clone(), 4, None).unwrap();
    state.begin_prompt("prompt-a");
    let first = record(&mut state, 1).unwrap();
    first.select(PermissionDecision::Allow);
    state.begin_prompt("prompt-a");
    assert!(Arc::ptr_eq(&first, &record(&mut state, 1).unwrap()));
    state.complete_prompt("foreign-prompt");
    assert!(Arc::ptr_eq(&first, &record(&mut state, 1).unwrap()));
    let held = budget.available_permits();
    state.complete_prompt("prompt-a");
    state.begin_prompt("prompt-b");
    assert_eq!(
        budget.available_permits(),
        held,
        "scope change never evicts uncertain storage"
    );
    let second = record(&mut state, 1).unwrap();
    assert!(!Arc::ptr_eq(&first, &second));
    assert!(second.answer().is_none());
    second.select(PermissionDecision::Deny);
    assert_eq!(
        second.answer().unwrap()["result"]["outcome"]["outcome"],
        "cancelled"
    );
    assert_eq!(
        first.answer().unwrap()["result"]["outcome"]["optionId"],
        "allow"
    );
}

#[test]
fn actual_permission_reply_keeps_first_intent_and_preferred_choice() {
    let options = [
        PermissionOption::new("always", "Always", PermissionOptionKind::AllowAlways),
        PermissionOption::new("reject", "Reject", PermissionOptionKind::RejectAlways),
        PermissionOption::new("once", "Once", PermissionOptionKind::AllowOnce),
        PermissionOption::new("deny", "Deny", PermissionOptionKind::RejectOnce),
        PermissionOption::new("second", "Second", PermissionOptionKind::AllowOnce),
    ];
    let mut state = PermissionState::with_test_budget(Arc::new(Semaphore::new(PROCESS_BYTES)), 4, None).unwrap();
    for (id, intent, expected) in [
        (1, PermissionDecision::Allow, Some("once")),
        (2, PermissionDecision::Deny, Some("deny")),
        (3, PermissionDecision::Abort, None),
    ] {
        let call = serde_json::json!(id);
        let entry = state.remember(&format!("{id:064x}"), &call, &options, false).unwrap();
        assert!(entry.answer().is_none());
        entry.select(intent);
        entry.select(PermissionDecision::Allow);
        let answer = entry.answer().unwrap();
        assert_eq!(answer["id"], call);
        let outcome = &answer["result"]["outcome"];
        assert_eq!(outcome["optionId"].as_str(), expected);
        assert_eq!(outcome["outcome"], if expected.is_some() { "selected" } else { "cancelled" });
    }
    let entry = state.remember(&format!("{:064x}", 4), &serde_json::json!(4), &options[..2], false).unwrap();
    entry.select(PermissionDecision::Deny);
    assert_eq!(entry.answer().unwrap()["result"]["outcome"]["optionId"], "reject");
}

#[test]
fn isolated_permission_tables_share_the_original_process_pool() {
    const TEST: &str = "hosted::permission_state_binding::tests::isolated_permission_tables_share_the_original_process_pool";
    if std::env::var_os("CMA_PERMISSION_POOL_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture", "--test-threads=1"])
            .env("CMA_PERMISSION_POOL_CHILD", "1")
            .output().unwrap();
        assert!(output.status.success(), "{}\n{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    }
    let first = PermissionState::new(None).unwrap();
    let second = PermissionState::new(None).unwrap();
    assert!(Arc::ptr_eq(first.process_pool(), second.process_pool()));
    let pool = first.process_pool().clone();
    assert!(pool.available_permits() < 8 * 1024 * 1024);
    drop((first, second));
    assert_eq!(pool.available_permits(), 8 * 1024 * 1024);
}

#[test]
fn reply_plan_preserves_the_original_allocation_manifest() {
    let node = 11 * size_of::<(String, serde_json::Value)>() + 14 * size_of::<usize>();
    let plan = reply_plan().unwrap();
    assert_eq!(plan.requested_bytes(), 6 * node + 256 + MAX_OPTION_BYTES + 256 + cma_sandbox_contract::ingress_budget::sizing::shared_owner_bytes::<serde_json::Value>());
    assert_eq!(plan.phase(), "permission control reply");
}

#[test]
fn reply_admission_precedes_materialization() {
    use cma_sandbox_contract::ingress_budget::ClassBounds;

    let root = IngressBudget::new(1024 * 1024);
    let floor = AllocationPlan::checked("permission fixture floor", &[64 * 1024]).unwrap();
    let policy = IngressOwnershipPolicy::new(root.clone(), ClassBounds::new(root.capacity_bytes(), floor, floor).unwrap()).unwrap();
    let control = policy.budget(IngressClass::Control);
    let pressure = policy.admit(IngressClass::Control, AllocationPlan::checked("reply pressure", &[control.available_bytes()]).unwrap()).unwrap();
    assert!(RetainedPermissionStorage::reserve_answer(&policy, || panic!("refused reply materialized")).is_err());
    drop(pressure);
    let answer = RetainedPermissionStorage::reserve_answer(&policy, || {
        assert_eq!(root.reserved_work_bytes(), reply_plan().unwrap().requested_bytes());
        serde_json::json!({"result": "accepted"})
    }).unwrap();
    assert_eq!(answer["result"], "accepted");
    drop(answer);
    root.assert_idle();
}
