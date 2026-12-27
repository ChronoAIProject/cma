use super::*;
use mongodb::bson::{deserialize_from_document, serialize_to_document, Bson};

/// An active, unused grant of `share` made with the request key `key`.
pub(super) fn grant(
    share: &GuildShareId,
    key: &str,
    granted_at: &str,
    expires_at: &str,
) -> GuildLaunchGrant {
    GuildLaunchGrant {
        grant_id: GuildLaunchGrantId::generate(),
        owner: SubjectId::new("owner-a"),
        guild_workspace_id: "gws_alpha".into(),
        share_id: share.clone(),
        agent_id: AgentId("agt_a".into()),
        mapping_version: 1,
        access: GuildLaunchAccess::Owner,
        state: GuildLaunchGrantState::Active,
        end: None,
        granted_at: granted_at.into(),
        expires_at: expires_at.into(),
        used_total: 0,
        usage_day: granted_at[..10].into(),
        used_today: 0,
        admission_fence: 0,
        key_sha256: layer2_core::document_artifacts::digest(key.as_bytes()),
        owner_last_disabled_ms: None,
    }
}

#[test]
fn a_stored_grant_is_read_back_only_when_it_is_whole() {
    let share = GuildShareId::generate();
    let active = grant(
        &share,
        "key-1",
        "2026-12-01T00:00:00Z",
        "2026-12-08T00:00:00Z",
    );
    let stored = serialize_to_document(&Record::new(&active).unwrap()).unwrap();
    assert_eq!(stored.get_str("_id").unwrap(), active.grant_id.as_str());
    assert_eq!(stored.get_str("owner").unwrap(), "owner-a");
    assert_eq!(stored.get_str("share_id").unwrap(), share.as_str());
    assert_eq!(stored.get_str("access").unwrap(), "owner");
    assert_eq!(stored.get_str("state").unwrap(), "active");
    assert_eq!(stored.get_i64("mapping_version").unwrap(), 1);
    assert_eq!(stored.get_str("usage_day").unwrap(), "2026-12-01");
    // The request key itself is never stored, and an active grant has no end.
    assert_eq!(stored.get_str("key_sha256").unwrap().len(), 64);
    assert!(!stored.contains_key("end"));
    let read = |row: Document| deserialize_from_document::<Record>(row).unwrap().decode();
    assert_eq!(read(stored.clone()), Ok(active.clone()));

    // What the database writes when a grant ends is read back as that end.
    let mut ended = stored.clone();
    ended.insert("state", "ended");
    ended.insert(
        "end",
        doc! {"reason":"share_changed","at":"2026-12-02T00:00:00Z","phase":"stopping"},
    );
    assert_eq!(
        read(ended.clone()),
        Ok(active.ended(
            GuildLaunchEndReason::ShareChanged,
            "2026-12-02T00:00:00Z".into()
        ))
    );
    assert_eq!(
        serialize_to_document(&Record::new(&read(ended.clone()).unwrap()).unwrap()).unwrap(),
        ended
    );
    // Every reason a grant ends for is stored under its own word, and
    // read back as that reason.
    for (reason, word) in [
        (GuildLaunchEndReason::Revoked, "revoked"),
        (GuildLaunchEndReason::Expired, "expired"),
        (GuildLaunchEndReason::ShareChanged, "share_changed"),
        (GuildLaunchEndReason::Exhausted, "exhausted"),
        (
            GuildLaunchEndReason::RemovedFromWorkspace,
            "removed_from_workspace",
        ),
    ] {
        let mut stored = ended.clone();
        let end = doc! {"reason":word,"at":"2026-12-02T00:00:00Z","phase":"stopping"};
        stored.insert("end", end);
        let expected = active.ended(reason, "2026-12-02T00:00:00Z".into());
        assert_eq!(read(stored.clone()), Ok(expected.clone()), "{word}");
        let written = serialize_to_document(&Record::new(&expected).unwrap()).unwrap();
        assert_eq!(written, stored, "{word}");
        assert_eq!(reason.as_str(), word);
    }

    let mut newer = stored.clone();
    newer.insert("document_schema_version", 2_i64);
    assert_eq!(read(newer), Err(GuildShareError::Unavailable));
    let mut torn = stored.clone();
    torn.insert("state", "ended");
    assert_eq!(read(torn), Err(GuildShareError::Unavailable));
    let mut negative = stored.clone();
    negative.insert("used_total", -1_i64);
    assert_eq!(read(negative), Err(GuildShareError::Unavailable));
    let mut unbounded = stored.clone();
    unbounded.insert("expires_at", "2027-01-01T00:00:00Z");
    assert_eq!(read(unbounded), Err(GuildShareError::Unavailable));
    for (field, value) in [("access", "admin"), ("state", "paused")] {
        let mut unknown = stored.clone();
        unknown.insert(field, value);
        assert!(
            deserialize_from_document::<Record>(unknown).is_err(),
            "{field}"
        );
    }
    let mut extended = stored;
    extended.insert("note", "unexpected");
    assert!(deserialize_from_document::<Record>(extended).is_err());

    let mut invalid = active;
    invalid.mapping_version = 0;
    assert!(Record::new(&invalid).is_err());
}

#[test]
fn when_its_owner_was_last_disabled_is_stored_only_with_a_grant_that_has_it() {
    const DISABLED_MS: i64 = 1_798_128_000_123;
    let share = GuildShareId::generate();
    let plain = grant(
        &share,
        "key-1",
        "2026-12-01T00:00:00Z",
        "2026-12-08T00:00:00Z",
    );
    let read = |row: Document| deserialize_from_document::<Record>(row).unwrap().decode();

    // With none, the grant is written exactly as before there was such a
    // field: a process that does not know the field reads it as ever.
    let stored = serialize_to_document(&Record::new(&plain).unwrap()).unwrap();
    let mut fields: Vec<_> = stored.keys().map(String::as_str).collect();
    fields.sort_unstable();
    let before = [
        "_id",
        "access",
        "admission_fence",
        "agent_id",
        "document_schema_version",
        "expires_at",
        "granted_at",
        "guild_workspace_id",
        "key_sha256",
        "mapping_version",
        "owner",
        "share_id",
        "state",
        "usage_day",
        "used_today",
        "used_total",
    ];
    assert_eq!(fields, before);
    // And such a row, from before the field, is read as having none.
    assert_eq!(read(stored.clone()), Ok(plain.clone()));

    // With one, it is a date, kept to the millisecond.
    let kept = GuildLaunchGrant {
        owner_last_disabled_ms: Some(DISABLED_MS),
        ..plain.clone()
    };
    let dated = serialize_to_document(&Record::new(&kept).unwrap()).unwrap();
    let at = dated.get_datetime("owner_last_disabled_at").unwrap();
    assert_eq!(at.timestamp_millis(), DISABLED_MS);
    assert_eq!(dated.len(), stored.len() + 1);
    assert_eq!(read(dated.clone()), Ok(kept.clone()));
    // An ended grant keeps it.
    let ended = kept.ended(GuildLaunchEndReason::Revoked, "2026-12-02T00:00:00Z".into());
    let row = serialize_to_document(&Record::new(&ended).unwrap()).unwrap();
    assert_eq!(read(row), Ok(ended));

    // Anything but a date in its place is not read as a time, or as none.
    for wrong in [
        Bson::String("2026-12-24T16:00:00Z".into()),
        Bson::Int64(DISABLED_MS),
        Bson::Boolean(true),
    ] {
        let mut row = dated.clone();
        row.insert("owner_last_disabled_at", wrong.clone());
        assert!(
            deserialize_from_document::<Record>(row).is_err(),
            "{wrong:?}"
        );
    }
}

#[test]
fn ending_a_grant_is_stamped_by_the_database() {
    let stages = ending(GuildLaunchEndReason::Revoked);
    let [stage] = &stages[..] else {
        panic!("one stage")
    };
    let set = stage.get_document("$set").unwrap();
    assert_eq!(set.get_str("state").unwrap(), "ended");
    let end = set.get_document("end").unwrap();
    assert_eq!(end.get_str("reason").unwrap(), "revoked");
    assert_eq!(end.get_str("phase").unwrap(), "stopping");
    assert_eq!(end.get_document("at").unwrap(), &server_now());
    let format = server_now();
    let format = format.get_document("$dateToString").unwrap();
    assert_eq!(format.get_str("date").unwrap(), "$$NOW");
    assert_eq!(format.get_str("timezone").unwrap(), "UTC");
}
