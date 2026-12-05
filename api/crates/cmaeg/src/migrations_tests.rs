use super::*;

#[tokio::test]
async fn manifests_preserve_published_checksums_without_database_io() {
    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=1")
        .await
        .unwrap();
    let db = client.database("fixture");
    let first = runner(&db).await.unwrap();
    let second = runner(&db).await.unwrap();
    // Captured from 57d9bd242c before relocating the schema definitions.
    let published = [
        (
            "gateway-base-v2",
            "393e41ea8724f20f78324b6ce645f7a8498121bd0faa1561cdc9517631a572fc",
        ),
        (
            "gateway-replicas-v1",
            "1265ac405ac5b13f0fa09b31b9db17c2bf5102da901475403e967bae69a26eda",
        ),
        (
            "gateway-activity-history-v1",
            "fa7c0dcb23303d6a1df6146dfe5a9ba2b8f6b82606792ebfe989c9d0fe633bcd",
        ),
        (
            "gateway-console-sessions-v1",
            "fc848adc186781803fef62efa444817463e3e5bf482b2afcb54b60d35be0cc36",
        ),
        (
            "gateway-automation-v6",
            "e983304ee33a0afd988e2bb1e1cf6cec4a79b51b08d5391f044d3abf6708ba54",
        ),
        (
            "gateway-worker-credentials-v1",
            "b5c4104b12f774439f1464542855a1b92fd24595c14b7a1e99cb1aced2c3a7b7",
        ),
        (
            "gateway-thread-fences-v1",
            "7beebd28ed81b5f8706d5c077b468d8556c2cd498f2151a3072f079d72f14fff",
        ),
        (
            "gateway-media-continuations-v1",
            "b02cddbfc6e2e547ff669110cd9b091af9b452de41d813aa0e3970abf8b63077",
        ),
        (
            "gateway-channel-create-fence-floor-v1",
            "8d7757660bde549fb332d89c9ffd4604acbfb552513ac7b3429965cd8b1b53b6",
        ),
        (
            "gateway-whatsapp-forms-v1",
            "733db0d4e827ac813e802bb8b434eda76958bb72643a97dab1276a52c741b028",
        ),
        (
            "gateway-sender-stop-v1",
            "12f2dd8de02ed68204b3a384330402b3927c8f3fbee6a514ff162c8b715f1aea",
        ),
    ];
    assert_eq!(MANIFESTS.len(), published.len());
    for (manifest, (id, checksum)) in MANIFESTS.iter().zip(published) {
        assert_eq!(manifest.id, id);
        let actual = first.manifest(id).unwrap();
        assert_ne!(actual.schema_fingerprint, [0; 32]);
        assert_eq!(actual.checksum(), checksum, "migration {id} changed");
        assert_eq!(actual.checksum(), second.manifest(id).unwrap().checksum());
    }
}
