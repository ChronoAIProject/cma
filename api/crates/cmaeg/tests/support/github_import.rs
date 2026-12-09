//! Offline import preserves GitHub and other channel definitions on replay.
use base64::{engine::general_purpose::STANDARD, Engine};
use cmaeg::records::{import::import, mongo};
use cmaeg_core::{
    channel::{ChannelDefinition, Source},
    seal::{seal_blob, MasterKeyRing},
};
use mongodb::{
    bson::{doc, Document},
    Database,
};

fn keys() -> MasterKeyRing {
    MasterKeyRing::parse(&format!("1:{}", STANDARD.encode([43; 32]))).unwrap()
}

fn row(id: &str, github: bool) -> String {
    let mut definition: ChannelDefinition = serde_json::from_str(include_str!(
        "../../../cmaeg-core/tests/fixtures/channel.json"
    ))
    .unwrap();
    if github {
        definition.sources.push(Source::Github {
            app_ref: "pilot".into(),
            installation_ids: vec![7],
            repository_ids: vec![42],
            deny_repository_ids: Vec::new(),
            events: vec!["issues".into()],
            actions: vec!["opened".into()],
            prompt_template: None,
        });
    }
    let blob = seal_blob(&keys(), definition.to_blob_json().to_string().as_bytes()).unwrap();
    serde_json::json!({"record_id":id,"owner":"legacy-channel","version":"3","blob":STANDARD.encode(blob)})
        .to_string()
}

pub async fn verify(db: &Database) -> Result<(), Box<dyn std::error::Error>> {
    mongo::migrate(db).await?;
    let channels = db.collection::<Document>(mongo::RECORDS);
    let plain = uuid::Uuid::new_v4().to_string();
    let github = uuid::Uuid::new_v4().to_string();
    let path = std::env::temp_dir().join(format!("cma-eg-github-import-{}", uuid::Uuid::new_v4()));
    std::fs::write(
        &path,
        format!("{}\n{}\n", row(&plain, false), row(&github, true)),
    )?;
    assert_eq!(import(db, &path).await?, 2);
    let first_plain = channels.find_one(doc! {"_id":&plain}).await?.unwrap();
    let first_github = channels.find_one(doc! {"_id":&github}).await?.unwrap();
    assert_eq!(import(db, &path).await?, 2);
    assert_eq!(
        channels.find_one(doc! {"_id":&plain}).await?,
        Some(first_plain)
    );
    assert_eq!(
        channels.find_one(doc! {"_id":&github}).await?,
        Some(first_github)
    );
    std::fs::remove_file(path)?;
    Ok(())
}
