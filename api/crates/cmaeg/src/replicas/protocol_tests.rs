use super::*;

#[tokio::test]
async fn unavailable_membership_read_refuses_legacy_startup() {
    let options = mongodb::options::ClientOptions::builder()
        .hosts(vec![mongodb::options::ServerAddress::Tcp {
            host: "127.0.0.1".into(),
            port: Some(1),
        }])
        .build();
    let client = mongodb::Client::with_options(options).unwrap();
    let records = client
        .database("replica_guard_fixture")
        .collection(crate::records::mongo::INTERACTIONS);
    client.shutdown().await;

    assert_eq!(verify_no_members(records).await, Err(Error::Unavailable));
}
