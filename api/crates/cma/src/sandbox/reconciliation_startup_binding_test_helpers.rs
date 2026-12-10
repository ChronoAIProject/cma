use super::*;

impl BindingObservation<'_> {
    pub(in crate::sandbox::reconciliation) async fn exercise_fixture_bindings(
        &self,
        publisher: &MongoBindingPublisher<'_>,
        scope: &WorkScope<'_>,
        readback: bool,
    ) {
        use mongodb::bson::{doc, Bson};

        let sandboxes = publisher.sandboxes;
        let filter = doc! { "_id": self.sandbox.id.as_str() };
        let row = sandboxes.find_one(filter.clone()).await.unwrap().unwrap();
        let record = row.get_document("record").unwrap();
        let runtime = record.get_document("runtime").unwrap();
        let home = record
            .get_document("lifecycle")
            .unwrap()
            .get_document("home")
            .unwrap();
        let mut new_runtime = runtime.clone();
        new_runtime.insert("runtime_id", "fixture-replacement");
        let mut new_home = home.clone();
        new_home.insert("released", true);
        let variants = [
            ("record.runtime", None, runtime, false),
            ("record.runtime", Some(Bson::Null), runtime, false),
            (
                "record.runtime",
                Some(Bson::String("malformed".into())),
                runtime,
                true,
            ),
            (
                "record.runtime",
                Some(Bson::Document(new_runtime)),
                runtime,
                false,
            ),
            (
                "record.lifecycle.home",
                Some(Bson::Document(new_home)),
                home,
                false,
            ),
        ];
        for (field, value, original, malformed) in variants {
            let update = match value {
                Some(value) => doc! { "$set": { (field): value } },
                None => doc! { "$unset": { (field): "" } },
            };
            sandboxes.update_one(filter.clone(), update).await.unwrap();
            let result = if readback {
                self.resolve_commit(
                    sandboxes,
                    std::time::Duration::from_millis(10),
                    std::future::pending(),
                )
                .await
            } else {
                publisher.publish_binding(scope, *self).await
            };
            sandboxes
                .update_one(filter.clone(), doc! { "$set": { (field): original } })
                .await
                .unwrap();
            if malformed {
                assert!(matches!(result, Err(SandboxStoreError::Corrupt(_))));
            } else if readback {
                assert!(matches!(result, Err(SandboxStoreError::Unavailable(_))));
            } else {
                assert_eq!(result.unwrap(), Publication::Superseded);
            }
            assert!(
                futures_util::FutureExt::now_or_never(publisher.sandbox_admitted.notified())
                    .is_none()
            );
        }
        let mut historical = home.clone();
        let request = historical.remove("request").unwrap();
        historical.insert("request", request);
        if readback || publisher.members.is_none() {
            historical.remove("released");
        }
        sandboxes
            .update_one(
                filter,
                doc! { "$set": { "record.lifecycle.home": historical } },
            )
            .await
            .unwrap();
    }
}
