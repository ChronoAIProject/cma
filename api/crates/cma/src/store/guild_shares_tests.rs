use super::*;
use mongodb::bson::{deserialize_from_document, serialize_to_document};

pub(super) fn share(owner: &str, guild_workspace_id: &str, lineage: &[&str]) -> GuildShare {
    let now = layer2_core::now_rfc3339();
    let agent_lineage: Vec<_> = lineage.iter().map(|id| AgentId((*id).into())).collect();
    GuildShare {
        share_id: GuildShareId::generate(),
        owner: SubjectId::new(owner),
        guild_workspace_id: guild_workspace_id.into(),
        current_agent_id: agent_lineage.last().unwrap().clone(),
        agent_lineage,
        state: GuildShareState::Active,
        mapping_version: 1,
        created_at: now.clone(),
        updated_at: now,
    }
}

#[test]
fn a_stored_record_is_read_back_only_when_it_is_whole() {
    let share = share("owner-a", "gws_alpha", &["agt_a", "agt_b"]);
    let stored = serialize_to_document(&Record::new(&share).unwrap()).unwrap();
    assert_eq!(stored.get_str("_id").unwrap(), share.share_id.as_str());
    assert_eq!(stored.get_str("owner").unwrap(), "owner-a");
    assert_eq!(stored.get_str("state").unwrap(), "active");
    assert_eq!(stored.get_i64("mapping_version").unwrap(), 1);
    assert_eq!(stored.get_array("agent_lineage").unwrap().len(), 2);
    let read = |row: Document| deserialize_from_document::<Record>(row).unwrap().decode();
    assert_eq!(read(stored.clone()), Ok(share.clone()));

    let mut newer = stored.clone();
    newer.insert("document_schema_version", 2_i64);
    assert_eq!(read(newer), Err(GuildShareError::Unavailable));
    let mut torn = stored.clone();
    torn.insert("current_agent_id", "agt_a");
    assert_eq!(read(torn), Err(GuildShareError::Unavailable));
    let mut negative = stored.clone();
    negative.insert("mapping_version", -1_i64);
    assert_eq!(read(negative), Err(GuildShareError::Unavailable));
    let mut extended = stored;
    extended.insert("note", "unexpected");
    assert!(deserialize_from_document::<Record>(extended).is_err());

    let mut invalid = share;
    invalid.mapping_version = 0;
    assert!(Record::new(&invalid).is_err());
}

#[test]
fn serving_needs_every_action_on_every_collection() {
    let status = |held: &[(&str, &[&str])]| {
        let privileges: Vec<_> = held
            .iter()
            .map(|(collection, actions)| {
                doc! {"resource":{"db":"fixture","collection":*collection},
                "actions":actions.to_vec()}
            })
            .collect();
        doc! {"authInfo":{"authenticatedUsers":[{"user":"fixture","db":"fixture"}],
        "authenticatedUserPrivileges":privileges}}
    };
    let all: Vec<&str> = collections().collect();
    assert_eq!(all.len(), 4);
    let without = |skipped: &str| -> Vec<(&str, &[&str])> {
        all.iter()
            .filter(|collection| **collection != skipped)
            .map(|collection| (*collection, &ACTIONS[..]))
            .collect()
    };
    assert!(authorized(&status(&without("")), "fixture").is_ok());
    assert!(authorized(&status(&[("", &ACTIONS)]), "fixture").is_ok());
    for collection in &all {
        assert!(
            authorized(&status(&without(collection)), "fixture").is_err(),
            "{collection}"
        );
        for missing in ACTIONS {
            let held: Vec<_> = ACTIONS
                .into_iter()
                .filter(|action| *action != missing)
                .collect();
            let mut privileges = without(collection);
            privileges.push((*collection, &held[..]));
            assert!(
                authorized(&status(&privileges), "fixture").is_err(),
                "{collection} {missing}"
            );
        }
    }
    assert!(authorized(&status(&[("agents", &ACTIONS)]), "fixture").is_err());
    assert!(authorized(&doc! {"authInfo":{"authenticatedUsers":[]}}, "fixture").is_err());
}

#[test]
fn guild_shares_require_explicit_activation() {
    let key = "CHRONO_GUILD_SHARES_ENABLED";
    for (setting, expected) in [(None, false), (Some("false"), false), (Some("true"), true)] {
        let mut lookup = |name: &str| Ok(setting.filter(|_| name == key).map(str::to_owned));
        let flags = crate::config::FeatureFlags::from_lookup(&mut lookup).unwrap();
        assert_eq!(flags.guild_shares, expected);
    }
    let mut lookup = |name: &str| Ok((name == key).then(|| "yes".to_owned()));
    assert!(crate::config::FeatureFlags::from_lookup(&mut lookup).is_err());
}
