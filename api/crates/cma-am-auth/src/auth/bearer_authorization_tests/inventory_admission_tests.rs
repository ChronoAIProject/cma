use super::*;
use crate::auth::RequestAuth;

fn request(
    f: &Fixture,
    token: &str,
    inventory: bool,
) -> tokio::task::JoinHandle<Result<Option<RequestAuth>, layer2_core::StoreError>> {
    let auth = f.auth.clone();
    let mut headers = HeaderMap::new();
    headers.insert("authorization", format!("Bearer {token}").parse().unwrap());
    tokio::spawn(async move {
        auth.resolve_request_with_proxy_inventory(&headers, inventory, None, false, false)
            .await
    })
}

#[tokio::test]
async fn inventory_burst_shares_queued_verification_with_priority_control() {
    let f = Fixture::new().await;
    let gate = f.block().await;
    let mut requests: Vec<_> = (0..8)
        .map(|i| request(&f, &format!("fixture-immediate-{i}"), true))
        .collect();
    f.arrived(8).await;
    let queued = "fixture-queued";
    requests.push(request(&f, queued, true));
    f.callers(queued, 1).await;
    let arrivals = &f.control.arrivals;
    assert!(
        tokio::time::timeout(Duration::from_millis(50), arrivals.acquire())
            .await
            .is_err(),
        "additional inventory leaders must wait before their first live check"
    );
    requests.push(request(&f, queued, false));
    tokio::time::timeout(Duration::from_millis(200), arrivals.acquire())
        .await
        .expect("the control must expedite the shared verification")
        .unwrap()
        .forget();
    gate.release.add_permits(9);
    for req in requests {
        assert!(req.await.unwrap().unwrap().is_some());
    }
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 9);
}

#[tokio::test]
async fn one_hundred_distinct_inventory_subjects_get_one_check_each() {
    let f = Fixture::new().await;
    f.control.token_subjects.store(true, Ordering::SeqCst);
    let requests: Vec<_> = (0..100)
        .map(|i| request(&f, &format!("fixture-list-{i}"), true))
        .collect();
    for (i, req) in requests.into_iter().enumerate() {
        let owner = req.await.unwrap().unwrap().unwrap();
        assert_eq!(
            owner.subject.as_str(),
            format!("fixture-subject-fixture-list-{i}")
        );
    }
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 100);
}

#[tokio::test]
async fn cancelling_inventory_waiters_releases_admission_for_fresh_checks() {
    let f = Fixture::new().await;
    let gate = f.block().await;
    let mut requests = Vec::new();
    for i in 0..crate::auth::inventory_admission::MAX_INVENTORY {
        let token = format!("fixture-list-{i}");
        requests.push(request(&f, &token, true));
        f.callers(&token, 1).await;
    }
    f.arrived(8).await;
    let overflow = request(&f, "fixture-overflow", true).await.unwrap();
    assert!(matches!(
        overflow,
        Err(layer2_core::StoreError::Unavailable(_))
    ));
    for req in &requests {
        req.abort();
    }
    for req in requests {
        assert!(matches!(req.await, Err(error) if error.is_cancelled()));
    }
    let before = f.control.introspection_calls.load(Ordering::SeqCst);
    assert_eq!(
        before, 8,
        "cancelled waiters must not dispatch an introspection"
    );
    gate.release.add_permits(65);
    assert!(request(&f, "fixture-overflow", true)
        .await
        .unwrap()
        .unwrap()
        .is_some());
    assert_eq!(
        f.control.introspection_calls.load(Ordering::SeqCst),
        before + 1
    );
}

#[tokio::test]
async fn inventory_admission_leaves_the_live_verification_budget_intact() {
    let f = Fixture::new().await;
    let gate = f.block().await;
    let active: Vec<_> = (0..8)
        .map(|i| request(&f, &format!("fixture-active-{i}"), true))
        .collect();
    f.arrived(8).await;
    let auth = f.auth.clone();
    let token = "fixture-late-check";
    let queued = tokio::spawn(async move {
        verify_optional_metadata(
            &auth,
            None,
            token,
            Duration::from_millis(300),
            BearerUse::Inventory,
        )
        .await
    });
    f.callers(token, 1).await;
    *f.control.gate.write().await = None;
    gate.release.add_permits(8);
    for req in active {
        assert!(req.await.unwrap().unwrap().is_some());
    }
    assert!(
        queued.await.unwrap().is_ok(),
        "admission time must not consume the live check budget"
    );
    assert_eq!(f.control.introspection_calls.load(Ordering::SeqCst), 9);
}
