//! The Guild stores under the generated runtime role alone, on a MongoDB that
//! enforces its grants. The isolation suite runs this against its fixture.
use super::tests::grant;
use super::*;
use crate::store::account_notices::{self, MongoAccountNoticeStore};
use crate::store::guild_events::{self, MongoGuildWorkEventStore};
use crate::store::guild_registrations::{self, MongoGuildRegistrationStore};
use crate::store::guild_runs::{self, MongoGuildRunStore};
use crate::store::guild_shares::{ready, MongoGuildShareStore};
use layer2_core::account_presence::{AccountDisableNotice, AccountNoticeStore as _};
use layer2_core::guild_shares::work::{
    GuildRegistrationStep, GuildRegistrationStore as _, GuildRunChange, GuildRunHold,
    GuildRunOpening, GuildRunStore as _, GuildTold, GuildWorkChange, GuildWorkEvent,
    GuildWorkEventStore as _,
};
use layer2_core::guild_shares::{
    launch::{
        GuildArchiveTodo, GuildArchiveTodoStore as _, GuildLaunchEndPhase,
        GuildLaunchEndingStore as _, GuildLaunchMarkStore as _, GuildLaunchStopReason,
        GuildLaunchUse, GuildLaunchUseStore as _, REFUSALS_KEPT, REFUSAL_KEPT_SECONDS,
    },
    GuildShare, GuildShareState, GuildShareStore as _,
};
use mongodb::{
    options::{ClientOptions, Credential},
    Client,
};
use std::time::{Duration, UNIX_EPOCH};

const ROLE: &str = "cma_am_runtime";

/// Signs in as a user that holds the runtime role and nothing else.
async fn runtime(uri: &str, database: &Database, user: &str) -> Database {
    let password = uuid::Uuid::new_v4().to_string();
    let roles = [doc! {"role": ROLE, "db": database.name()}];
    database
        .run_command(doc! {"createUser": user, "pwd": &password, "roles": roles.to_vec()})
        .await
        .unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.credential = Some(
        Credential::builder()
            .username(user.to_owned())
            .password(password)
            .source(database.name().to_owned())
            .build(),
    );
    Client::with_options(options)
        .unwrap()
        .database(database.name())
}

pub(in crate::store) async fn verify_runtime() {
    let uri = std::env::var("CMA_AUTHENTICATED_TEST_MONGODB_URI").unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("cma_guild_grant_{}", uuid::Uuid::new_v4().simple());
    let database = admin.database(&name);
    // The migration operator runs the schema steps. The runtime only serves.
    crate::store::prepare_guild_shares_for_test(&database).await;
    crate::store::prepare_guild_launch_for_test(&database).await;
    crate::store::prepare_guild_launch_marks_for_test(&database).await;
    crate::store::prepare_account_notices_for_test(&database).await;
    crate::store::prepare_guild_events_for_test(&database).await;
    crate::store::prepare_guild_registrations_for_test(&database).await;
    crate::store::prepare_guild_runs_for_test(&database).await;
    let role = crate::store::isolation::role(&name);
    database.run_command(role.clone()).await.unwrap();
    let served = runtime(&uri, &database, "guild-runtime").await;

    // This server enforces the role: a collection outside it is refused.
    let foreign = served
        .collection::<Document>("im_images")
        .find_one(doc! {})
        .await
        .unwrap_err();
    assert!(matches!(foreign.kind.as_ref(), mongodb::error::ErrorKind::Command(c) if c.code == 13));
    assert_eq!(ready(&served).await, Ok(()));

    // The clock is a collectionless aggregate. The role names no grant for it.
    let (shares, grants) = (
        MongoGuildShareStore::handles(&served),
        MongoGuildLaunchGrantStore::handles(&served),
    );
    let now = grants.now().await.unwrap();
    let seconds = layer2_core::seconds_from_rfc3339(&now).unwrap();
    let later = layer2_core::rfc3339_at(UNIX_EPOCH + Duration::from_secs(seconds + 3600));

    let first = grant(&GuildShareId::generate(), "key-1", &now, &later);
    let share = GuildShare {
        share_id: first.share_id.clone(),
        owner: first.owner.clone(),
        guild_workspace_id: first.guild_workspace_id.clone(),
        current_agent_id: first.agent_id.clone(),
        agent_lineage: vec![first.agent_id.clone()],
        state: GuildShareState::Active,
        mapping_version: 1,
        created_at: now.clone(),
        updated_at: now.clone(),
    };
    shares.insert(&share).await.unwrap();
    assert_eq!(
        grants.insert(&first).await,
        Ok(GuildLaunchGrantInsert::Inserted)
    );
    assert_eq!(
        grants.active(&share.share_id).await,
        Ok(Some(first.clone()))
    );
    assert_eq!(
        grants.for_key(&share.share_id, &first.key_sha256).await,
        Ok(Some(first.clone()))
    );
    assert_eq!(
        grants.list(&share.share_id, None, 10).await,
        Ok(vec![first.clone()])
    );

    // Changing the share ends its grant in one transaction under this role.
    let mut cancelled = share.clone();
    cancelled.state = GuildShareState::Cancelled;
    cancelled.mapping_version = 2;
    shares.replace(1, &cancelled).await.unwrap();
    let ended = grants.get(&first.grant_id).await.unwrap().unwrap();
    assert_eq!(
        ended.end.map(|end| end.reason),
        Some(GuildLaunchEndReason::ShareChanged)
    );
    let second = grant(&share.share_id, "key-2", &now, &later);
    grants.insert(&second).await.unwrap();
    let revoked = grants
        .end(&second.grant_id, GuildLaunchEndReason::Revoked)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(revoked.state, GuildLaunchGrantState::Ended);

    // What a launch adds under the same role: its use records, and the grant
    // read with the server's clock inside the command store's transaction.
    let uses = MongoGuildLaunchUseStore::handles(&served);
    let refused = GuildLaunchUse::refused(&cancelled, Some(&revoked), "run-1", "refused", &now);
    assert_eq!(uses.refuse(&refused).await, Ok(refused.clone()));
    assert_eq!(
        uses.for_key(&share.share_id, "run-1").await,
        Ok(Some(refused))
    );
    assert_eq!(uses.open(&share.share_id).await, Ok(None));
    let mut session = served.client().start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    let read = start::grant_now(&served, revoked.grant_id.as_str(), &mut session)
        .await
        .ok()
        .flatten();
    session.commit_transaction().await.unwrap();
    let (read, clock) = read.expect("the role reads a grant and the clock in a transaction");
    assert_eq!(read, revoked);
    assert!(layer2_core::seconds_from_rfc3339(&clock).is_some());

    // What the ending rounds do under the same role: their three scans,
    // the one notice a grant leaves, and the ending marked complete.
    let ending = MongoGuildLaunchEndingStore::handles(&served);
    let in_progress = ending.stopping(None, 10).await.unwrap();
    assert_eq!((in_progress.rows.len(), in_progress.unreadable), (2, 0));
    assert_eq!(ending.active(None, 10).await.unwrap().rows, vec![]);
    assert_eq!(ending.open_uses(None, 10).await.unwrap().rows, vec![]);
    let notice = GuildArchiveTodo::owed(&revoked, &now).unwrap();
    ending.owe(&notice).await.unwrap();
    ending.owe(&notice).await.unwrap();
    let notices = database.collection::<Document>(ARCHIVE_TODOS);
    assert_eq!(notices.count_documents(doc! {}).await.unwrap(), 1);
    ending.exhaust(&revoked, 1).await.unwrap();
    ending.finish(&revoked.grant_id).await.unwrap();
    let finished = grants.get(&revoked.grant_id).await.unwrap().unwrap();
    assert_eq!(
        finished.end.map(|end| (end.reason, end.phase)),
        Some((GuildLaunchEndReason::Revoked, GuildLaunchEndPhase::Done))
    );
    assert_eq!(ending.stopping(None, 10).await.unwrap().rows.len(), 1);

    // The owner's page of a grant's runs, and the room a full share makes
    // for a new refusal by dropping its oldest one.
    assert_eq!(
        uses.list(&revoked.grant_id, None, 10).await.unwrap().len(),
        1
    );
    for index in 1..REFUSALS_KEPT {
        let key = format!("kept-{index}");
        let kept = GuildLaunchUse::refused(&cancelled, Some(&revoked), &key, "refused", &now);
        assert_eq!(uses.refuse(&kept).await, Ok(kept));
    }
    let day_later = seconds + REFUSAL_KEPT_SECONDS + 1;
    let day_later = layer2_core::rfc3339_at(UNIX_EPOCH + Duration::from_secs(day_later));
    let newest =
        GuildLaunchUse::refused(&cancelled, Some(&revoked), "newest", "refused", &day_later);
    assert_eq!(uses.refuse(&newest).await, Ok(newest));
    let stored = database.collection::<Document>(USES);
    assert_eq!(
        stored.count_documents(doc! {}).await.unwrap(),
        REFUSALS_KEPT as u64
    );

    // What is recorded against a use under the same role: its stop and its
    // wait for an approval, each a conditional write stamped by the server,
    // and the mark read inside the command store's transaction.
    let marks = MongoGuildLaunchMarkStore::handles(&served);
    let marked = GuildLaunchUse::refused(&cancelled, Some(&revoked), "marked", "refused", &now);
    assert_eq!(marks.get(&marked.use_id).await, Ok(None));
    marks.wait(&marked).await.unwrap();
    let stopped = marks.stop(&marked, GuildLaunchStopReason::Unstarted).await;
    let stopped = stopped.unwrap();
    let since = stopped.waiting_since.clone().unwrap();
    assert_eq!(stopped.owner, marked.owner);
    assert_eq!(marks.get(&marked.use_id).await, Ok(Some(stopped.clone())));
    let lifted = stopped.stop.as_ref().unwrap();
    marks.lift(&marked.use_id, lifted).await.unwrap();
    assert_eq!(marks.overdue(&marked.use_id, &since).await, Ok(true));
    marks.resume(&marked.use_id, &since).await.unwrap();
    let mut session = served.client().start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    let held = marks::stopped_in(&served, marked.use_id.as_str(), &mut session).await;
    let held = held.ok();
    session.commit_transaction().await.unwrap();
    assert_eq!(held, Some(true), "the role reads a mark in a transaction");
    let overdue = marks.get(&marked.use_id).await.unwrap().unwrap();
    assert_eq!(
        (overdue.stop.map(|stop| stop.reason), overdue.waiting_since),
        (Some(GuildLaunchStopReason::ApprovalOverdue), None)
    );

    // What holds grants to their owners' accounts under the same role: a
    // notice founded and stamped by the server, and the one write that
    // ends what its person gave.
    assert_eq!(account_notices::ready(&served).await, Ok(()));
    let notices = MongoAccountNoticeStore::handles(&served);
    let third = grant(&GuildShareId::generate(), "key-3", &now, &later);
    grants.insert(&third).await.unwrap();
    let disabled = AccountDisableNotice {
        notice_id: "notice-1".into(),
        subject: third.owner.clone(),
        disabled_at: now.clone(),
    };
    assert_eq!(notices.record(&disabled).await, Ok(true));
    assert_eq!(notices.record(&disabled).await, Ok(false));
    let due = notices.due(10).await.unwrap();
    assert_eq!(due.len(), 1);
    let until = due[0].covers_until().unwrap();
    assert_eq!(grants.end_for_owner(&third.owner, &until).await, Ok(1));
    assert_eq!(grants.end_for_owner(&third.owner, &until).await, Ok(0));
    notices.put_off("notice-1", &until).await.unwrap();
    assert_eq!(notices.due(10).await.unwrap(), vec![]);
    notices.finish("notice-1").await.unwrap();
    let withdrawn = grants.get(&third.grant_id).await.unwrap().unwrap();
    assert_eq!(
        withdrawn.end.map(|end| end.reason),
        Some(GuildLaunchEndReason::Revoked)
    );

    let privilege = |collection: &str| {
        let privileges = role.get_array("privileges").unwrap().iter();
        let found = privileges.into_iter().find(|grant| {
            let resource = grant.as_document().unwrap().get_document("resource");
            resource.unwrap().get_str("collection").ok() == Some(collection)
        });
        found.unwrap().clone()
    };
    // Without the role's grant on the marks the store is refused, and so
    // would serving be, while the grants still read.
    database
        .run_command(doc! {"revokePrivilegesFromRole": ROLE, "privileges": [privilege(MARKS)]})
        .await
        .unwrap();
    let unmarked = runtime(&uri, &database, "guild-runtime-unmarked").await;
    let marks = MongoGuildLaunchMarkStore::handles(&unmarked);
    assert_eq!(
        marks.get(&marked.use_id).await,
        Err(GuildShareError::Unavailable)
    );
    assert!(ready(&unmarked).await.is_err());
    let grants = MongoGuildLaunchGrantStore::handles(&unmarked);
    assert!(grants.get(&revoked.grant_id).await.unwrap().is_some());
    // The notices are another collection with a grant of their own.
    assert_eq!(account_notices::ready(&unmarked).await, Ok(()));
    let notices = privilege(account_notices::COLLECTION);
    database
        .run_command(doc! {"revokePrivilegesFromRole": ROLE, "privileges": [notices]})
        .await
        .unwrap();
    let unheard = runtime(&uri, &database, "guild-runtime-unheard").await;
    assert!(account_notices::ready(&unheard).await.is_err());
    let notices = MongoAccountNoticeStore::handles(&unheard);
    assert!(notices.record(&disabled).await.is_err());
    // What Guild reports is one more collection with a grant of its own.
    // The role records an event, and confirms one that was there already.
    let reported = [GuildWorkEvent {
        event_id: "evt_1".into(),
        guild_workspace_id: "wsp_1".into(),
        sequence: None,
        change: GuildWorkChange::ConnectionChanged,
    }];
    assert_eq!(guild_events::ready(&unheard).await, Ok(()));
    let events = MongoGuildWorkEventStore::handles(&unheard);
    assert_eq!(events.record(&reported).await, Ok(1));
    assert_eq!(events.record(&reported).await, Ok(0));
    let reports = privilege(guild_events::COLLECTION);
    database
        .run_command(doc! {"revokePrivilegesFromRole": ROLE, "privileges": [reports]})
        .await
        .unwrap();
    let untold = runtime(&uri, &database, "guild-runtime-untold").await;
    assert!(guild_events::ready(&untold).await.is_err());
    let events = MongoGuildWorkEventStore::handles(&untold);
    assert!(events.record(&reported).await.is_err());
    // What the workspaces are told is one more again. Under the role a
    // record is made, claimed, written to and removed, and the notice an
    // ended grant left is read and removed.
    assert_eq!(guild_registrations::ready(&untold).await, Ok(()));
    let told = MongoGuildRegistrationStore::handles(&untold);
    let listed = [share.share_id.clone()];
    told.enroll(&listed[0], &share.guild_workspace_id)
        .await
        .unwrap();
    assert_eq!(told.enrolled(&listed).await, Ok(listed.to_vec()));
    let claimed = told.claim().await.unwrap().unwrap();
    assert_eq!(told.intend(&claimed, &GuildTold::Withdrawn).await, Ok(true));
    let waiting = GuildRegistrationStep::Waiting(Duration::from_secs(60));
    assert_eq!(told.settle(&claimed, &waiting).await, Ok(true));
    assert_eq!(told.get(&listed[0]).await.unwrap().unwrap().claim, 1);
    told.hasten(&listed[0]).await.unwrap();
    let claimed = told.claim().await.unwrap().unwrap();
    assert_eq!(told.remove(&claimed).await, Ok(true));
    let owed = MongoGuildLaunchEndingStore::handles(&untold);
    assert_eq!(
        owed.owed(None, 10).await.unwrap().rows,
        vec![notice.clone()]
    );
    owed.discharge(&notice.grant_id).await.unwrap();
    assert_eq!(owed.owed(None, 10).await.unwrap().rows, vec![]);
    let records = privilege(guild_registrations::COLLECTION);
    database
        .run_command(doc! {"revokePrivilegesFromRole": ROLE, "privileges": [records]})
        .await
        .unwrap();
    let unlisted = runtime(&uri, &database, "guild-runtime-unlisted").await;
    assert!(guild_registrations::ready(&unlisted).await.is_err());
    let told = MongoGuildRegistrationStore::handles(&unlisted);
    assert!(told.claim().await.is_err());
    assert!(told.enroll(&listed[0], "gws_alpha").await.is_err());
    // And the work a share holds from its workspace: recorded, claimed,
    // written to, put down and removed under the role.
    assert_eq!(guild_runs::ready(&unlisted).await, Ok(()));
    let held = MongoGuildRunStore::handles(&unlisted);
    let work = GuildRunOpening {
        share_id: share.share_id.clone(),
        guild_workspace_id: share.guild_workspace_id.clone(),
        agent_ref: "agt_1".into(),
        work_item_id: "wki_1".into(),
        ask_key: "cma-ask-1".into(),
    };
    assert_eq!(held.open(&work).await, Ok(true));
    let claimed = held.claim().await.unwrap().unwrap();
    let given = GuildRunChange::Taken(GuildRunHold {
        run_id: "run_1".into(),
        fence: 1,
    });
    assert_eq!(held.change(&claimed, &given).await, Ok(true));
    let rested = held.rest(&claimed, Duration::ZERO, false).await;
    assert_eq!(rested, Ok(true));
    assert_eq!(held.get(&work.share_id).await.unwrap().unwrap().claim, 1);
    let claimed = held.claim().await.unwrap().unwrap();
    assert_eq!(held.close(&claimed).await, Ok(true));
    let runs = privilege(guild_runs::COLLECTION);
    database
        .run_command(doc! {"revokePrivilegesFromRole": ROLE, "privileges": [runs]})
        .await
        .unwrap();
    let idle = runtime(&uri, &database, "guild-runtime-idle").await;
    assert!(guild_runs::ready(&idle).await.is_err());
    let held = MongoGuildRunStore::handles(&idle);
    assert!(held.claim().await.is_err());
    assert!(held.open(&work).await.is_err());

    // Take the role's grant on the collection away: the store is refused and
    // serving would be too, while the clock still reads.
    database
        .run_command(doc! {"revokePrivilegesFromRole": ROLE, "privileges": [privilege(GRANTS)]})
        .await
        .unwrap();
    let confined = runtime(&uri, &database, "guild-runtime-confined").await;
    let grants = MongoGuildLaunchGrantStore::handles(&confined);
    assert_eq!(
        grants.active(&share.share_id).await,
        Err(GuildShareError::Unavailable)
    );
    assert!(ready(&confined).await.is_err());
    assert!(layer2_core::seconds_from_rfc3339(&grants.now().await.unwrap()).is_some());
    database.drop().await.unwrap();
}
