use super::*;

async fn wait_ready(node: &Node, expected: bool) {
    tokio::time::timeout(Duration::from_secs(8), async {
        while node.readiness.report().ready != expected {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("expected replica readiness={expected}"));
}

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn eg_membership_ambiguous_renewal_reconciles_exact_version() {
    let fixture = Fixture::new().await;
    let node = fixture.node(1).await;
    assert_eq!(fixture.member_version().await, 1);
    fixture.obscure_next_commit().await;
    wait_ready(&node, false).await;
    assert!(!node.control.is_draining());
    assert_eq!(fixture.member_version().await, 2);
    wait_ready(&node, true).await;
    assert_eq!(fixture.member_version().await, 2);
    assert!(!node.control.is_draining());
    drop(node);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn eg_membership_transient_failure_recovers_before_confirmed_deadline() {
    let fixture = Fixture::new().await;
    let node = fixture.node(1).await;
    assert!(node.readiness.report().ready);
    fixture.delay_next_find().await;
    wait_ready(&node, false).await;
    assert!(
        !node.control.is_draining(),
        "a live lease must survive a read timeout"
    );
    assert_eq!(
        crate::ingress::routing_store::AdmissionQueue::check_admission(&node.partitions),
        Err(crate::ingress::routing_store::AdmissionError::Unavailable)
    );
    wait_ready(&node, true).await;
    assert!(!node.control.is_draining());
    assert!(
        crate::ingress::routing_store::AdmissionQueue::check_admission(&node.partitions).is_ok()
    );
    drop(node);
    fixture.cleanup().await;
}
