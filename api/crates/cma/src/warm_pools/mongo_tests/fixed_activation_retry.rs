use super::*;
use mongodb::event::{command::CommandEvent, EventHandler};
use mongodb::options::ClientOptions;
use std::sync::Mutex;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn fixed_defaults_retry_aborted_agent_pool_activation() {
    for (faults, expected_hits) in [(1_i32, 1_i64), (6, 5)] {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let app = format!("fixed-activate-{suffix}");
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app.clone());
        let commands = Arc::new(Mutex::new(Vec::new()));
        let observed = commands.clone();
        options.command_event_handler = Some(EventHandler::callback(move |event| match event {
            CommandEvent::Started(event)
                if event.command.get_str("update").ok() == Some("native_warm_pool_targets") =>
            {
                observed.lock().unwrap().push(event.command);
            }
            _ => {}
        }));
        let client = mongodb::Client::with_options(options).unwrap();
        let db = client.database(&format!("fixed_activate_{suffix}"));
        let store = Arc::new(MongoNativeWarmPools::open(&db, "test").await.unwrap());
        let image = resize::pinned("standard", 'a');
        let pools = resize::deployment(store.clone(), resize::Planner::default(), &image, None);
        let target = pools.prepare_released_image(&image, false).await.unwrap();
        let rows = db.collection::<Document>("native_warm_pool_targets");
        let find_target = || rows.find_one(doc! {"_id": &target.id});
        let before = find_target().await.unwrap().unwrap();
        assert!(target.activated_at.is_none() && target.agent_plan_activated_at.is_none());
        commands.lock().unwrap().clear();
        let admin = client.database("admin");
        let armed = admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": faults},
                "data": {"appName": app, "namespace": format!("{}.native_warm_pool_targets", db.name()),
                    "failCommands": ["update"], "errorCode": 112_i32,
                    "errorLabels": ["TransientTransactionError"]},
            })
            .await
            .unwrap();
        let outcome = Box::pin(pools.ensure_fixed_defaults()).await;
        let disarmed = admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        assert_eq!(
            failpoint_count(&disarmed) - failpoint_count(&armed),
            expected_hits
        );
        let coordination = db
            .collection::<Document>("platform_settings")
            .find_one(doc! {"_id": "agent_pool_activation:test"})
            .await
            .unwrap();
        let after = find_target().await.unwrap().unwrap();
        let captured = std::mem::take(&mut *commands.lock().unwrap());
        if faults == 1 {
            assert_eq!(outcome, Ok(false));
            assert_eq!(captured.len(), 2);
            assert_eq!(coordination.unwrap().get_i64("decision_fence").unwrap(), 1);
            let active = pools.active_default_target(&image, false).await.unwrap();
            assert_eq!(
                (active.id, active.plan, active.revision),
                (target.id.clone(), target.plan, target.revision)
            );
            assert!(active.activated_at.is_some() && active.agent_plan_activated_at.is_some());
        } else {
            assert_eq!(outcome, Err(WarmPoolError::Unavailable));
            assert_eq!(captured.len(), 5);
            assert!(coordination.is_none());
            assert_eq!(after, before);
        }
        let mut transactions = Vec::new();
        let mut first_selector = None;
        for command in &captured {
            let transaction = (
                command.get("lsid").unwrap(),
                command.get("txnNumber").unwrap(),
            );
            assert!(!transactions.contains(&transaction));
            transactions.push(transaction);
            let [update] = command.get_array("updates").unwrap().as_slice() else {
                panic!("expected one activation update");
            };
            let selector = update.as_document().unwrap().get_document("q").unwrap();
            assert_eq!(selector.get_str("_id").unwrap(), target.id);
            assert_eq!(*first_selector.get_or_insert(selector), selector);
        }
        db.drop().await.unwrap();
    }
}

fn failpoint_count(reply: &Document) -> i64 {
    reply
        .get_i64("count")
        .unwrap_or_else(|_| i64::from(reply.get_i32("count").unwrap()))
}
