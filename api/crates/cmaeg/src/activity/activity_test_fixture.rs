use super::*;
use crate::ingress::routing_store::test_server::Row;
use cmaeg_core::seal::ChannelPointer;

pub(super) fn insert_fixture_channel(
    server: &Server,
    request: &mut LaunchRequest,
) -> (Creator, reqwest::Url) {
    let mut channel = (*request.channel).clone();
    let url = server
        .records
        .record_url(channel.definition.record_id.as_str())
        .unwrap();
    channel.pointer = ChannelPointer {
        v: 1,
        record_id: channel.definition.record_id.clone(),
        record_url: url.to_string(),
    };
    channel.id = channel.pointer.seal_id(&fixture::keys()).unwrap();
    let creator = Creator {
        subject: channel.definition.owner.subject.clone(),
        token_hash: "fixture".into(),
        organization: false,
    };
    server.memory.channels.lock().unwrap().insert(
        channel.definition.record_id.to_string(),
        Row {
            owner: creator.subject.clone(),
            blob: seal_blob(
                &fixture::keys(),
                &serde_json::to_vec(&channel.definition.to_blob_json()).unwrap(),
            )
            .unwrap(),
            expiry: time::OffsetDateTime::now_utc().unix_timestamp() + 3600,
            version: 1,
        },
    );
    request.channel = Arc::new(channel);
    (creator, url)
}
