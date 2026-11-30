use super::*;
use cma_runtime_policy::{
    RegistryV1, Revision, RuntimeSwitchKey, Scope, SnapshotCell, SnapshotVersion, ValidatedSnapshot,
};
use std::time::Instant;

#[tokio::test]
async fn outbound_policy_flips_keep_prepared_replay_and_committed_send() {
    let mut f = Fixture::new(Platform::Telegram).await;
    let scope = Scope::EventGateway;
    let cell = Arc::new(SnapshotCell::platform(scope));
    let epoch = uuid::Uuid::new_v4();
    let install = |revision, enabled, age| {
        let mut values = RegistryV1::defaults(scope);
        values.insert(RuntimeSwitchKey::OutboundMessages, enabled);
        let version = SnapshotVersion::v1(epoch, Revision::new(revision).unwrap());
        let snapshot = ValidatedSnapshot::from_effective(version, scope, values).unwrap();
        cell.install(snapshot, Instant::now(), age).unwrap();
    };
    f.state.providers = Arc::new(
        ProviderClient::new(
            registry(f.provider.base_url()),
            Duration::from_secs(1),
            Duration::from_secs(1),
            4,
        )
        .unwrap()
        .with_runtime_policy(cell.clone()),
    );
    let caller = owner();
    let prepare = |key| outbound::prepare(&f.state, &caller, &f.channel, key, request());

    assert_eq!(
        prepare("cold")
            .await
            .err()
            .expect("outbound admission should be refused")
            .status,
        403
    );
    install(0, false, Duration::ZERO);
    assert_eq!(
        prepare("off")
            .await
            .err()
            .expect("outbound admission should be refused")
            .status,
        403
    );
    install(1, true, Duration::ZERO);
    let to_send = prepare("send").await.unwrap();
    let to_cancel = prepare("cancel").await.unwrap();
    install(2, true, Duration::from_secs(31));
    assert_eq!(
        prepare("stale")
            .await
            .err()
            .expect("outbound admission should be refused")
            .status,
        403
    );
    assert_eq!(
        prepare("send").await.unwrap().delivery_id,
        to_send.delivery_id
    );
    assert_eq!(
        outbound::commit(
            &f.state,
            &owner(),
            &f.channel,
            &to_send.delivery_id,
            message()
        )
        .await
        .err()
        .expect("outbound admission should be refused")
        .status,
        403
    );
    assert_eq!(f.probe.calls.load(Ordering::SeqCst), 0);
    install(3, true, Duration::ZERO);
    f.probe.blocked.store(true, Ordering::SeqCst);
    let send = outbound::commit(
        &f.state,
        &caller,
        &f.channel,
        &to_send.delivery_id,
        message(),
    );
    let disable = async {
        tokio::time::timeout(Duration::from_secs(2), f.probe.entered.notified())
            .await
            .unwrap();
        install(4, false, Duration::ZERO);
        f.probe.release.notify_one();
    };
    let (result, ()) = tokio::join!(send, disable);
    assert_eq!(result.unwrap().delivery.unwrap().kind(), "confirmed");
    assert_eq!(
        prepare("disabled")
            .await
            .err()
            .expect("outbound admission should be refused")
            .status,
        403
    );
    assert_eq!(
        prepare("send").await.unwrap().status,
        OutboundStatus::Committed
    );
    assert_eq!(
        outbound::commit(
            &f.state,
            &owner(),
            &f.channel,
            &to_send.delivery_id,
            message()
        )
        .await
        .unwrap()
        .status,
        OutboundStatus::Committed
    );
    assert_eq!(
        outbound::cancel(&f.state, &owner(), &f.channel, &to_cancel.delivery_id)
            .await
            .unwrap()
            .status,
        OutboundStatus::Cancelled
    );
    assert_eq!(f.probe.calls.load(Ordering::SeqCst), 1);
    f.close().await;
}
