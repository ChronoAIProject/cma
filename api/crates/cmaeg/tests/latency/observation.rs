//! Retain the actual HTTP timing handle across asynchronous durable admission.
use cmaeg::telemetry::timing::IngressTiming;
use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock},
    time::Duration,
};

fn pending() -> &'static Mutex<BTreeMap<String, IngressTiming>> {
    static PENDING: OnceLock<Mutex<BTreeMap<String, IngressTiming>>> = OnceLock::new();
    PENDING.get_or_init(Mutex::default)
}

pub fn retain(timing: IngressTiming, response: &mut axum::response::Response) {
    if response.status() == axum::http::StatusCode::ACCEPTED {
        let id = uuid::Uuid::new_v4().to_string();
        pending().lock().unwrap().insert(id.clone(), timing);
        response
            .headers_mut()
            .insert("x-fixture-timing", id.parse().unwrap());
    }
}

pub async fn written(id: &str) -> String {
    let timing = pending()
        .lock()
        .unwrap()
        .remove(id)
        .expect("original ingress timing");
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let header = timing.header();
            if !header.contains("not_written") {
                return header;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("provider transport records its actual first socket write")
}
