//! A replayed access event gives exactly the stored Sandbox and the stored receipt.
use cma_sandbox_domain::sandbox::service_access::replay::{access_replay_accepted, AccessReceipt};
use cma_sandbox_domain::sandbox::Sandbox;
use cma_sandbox_domain::sandbox_event::SandboxEventKind;
use cma_sandbox_domain::sandbox_origin::SandboxOrigin;
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::SandboxModelError;
use cma_types::ServiceId;
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;

mod sandbox_support;
use sandbox_support::{sandbox, Provider};

const LATER: &str = "2026-01-02T03:04:06Z";
const LATEST: &str = "2026-01-02T03:04:07Z";

fn services(names: &[&str]) -> Vec<ServiceId> {
    names.iter().map(|name| ServiceId::new(*name)).collect()
}

/// Every value inside a stored record, by its path.
fn leaves(value: &Value, path: &str, found: &mut Vec<String>) {
    match value {
        Value::Object(fields) if !fields.is_empty() => fields
            .iter()
            .for_each(|(name, value)| leaves(value, &format!("{path}/{name}"), found)),
        Value::Array(entries) if !entries.is_empty() => entries
            .iter()
            .enumerate()
            .for_each(|(index, value)| leaves(value, &format!("{path}/{index}"), found)),
        _ => found.push(path.to_owned()),
    }
}

/// The same record with one changed value, for every change that can still be read.
fn altered<T: DeserializeOwned + Serialize + PartialEq>(record: &T) -> Vec<(String, T)> {
    let stored = serde_json::to_value(record).unwrap();
    let mut paths = Vec::new();
    leaves(&stored, "", &mut paths);
    let mut records = Vec::new();
    for path in paths {
        let changes = match stored.pointer(&path).unwrap() {
            Value::String(text) => vec![
                json!(format!("{text}x")),
                json!(LATEST),
                json!("paused"),
                json!("active"),
                json!("lifecycle"),
                json!("complete"),
            ],
            Value::Number(number) => vec![json!(number.as_u64().unwrap() + 1)],
            Value::Bool(flag) => vec![json!(!flag)],
            Value::Array(_) => vec![json!(["other"])],
            _ => vec![json!("other")],
        };
        for change in changes {
            let mut changed = stored.clone();
            *changed.pointer_mut(&path).unwrap() = change;
            if let Ok(changed) = serde_json::from_value::<T>(changed) {
                if changed != *record {
                    records.push((path.clone(), changed));
                }
            }
        }
    }
    records
}

fn replay_refuses_every_change(
    original: &Sandbox<Provider>,
    next: &Sandbox<Provider>,
    event: &SandboxEventKind,
) -> BTreeSet<String> {
    let check = |next: &Sandbox<Provider>, event: &SandboxEventKind| {
        original.validate_service_access_transaction(next, event, LATER)
    };
    assert_eq!(check(next, event), Ok(()));
    let mut fields = BTreeSet::new();
    for (path, changed) in altered(next) {
        assert!(check(&changed, event).is_err(), "{path}");
        fields.insert(path.split('/').nth(1).unwrap().to_owned());
    }
    let mut launched = next.clone();
    launched.origin = SandboxOrigin::Trigger {
        launch_id: "launch-a".into(),
    };
    assert!(check(&launched, event).is_err());
    fields.insert("origin".to_owned());
    for (path, changed) in altered(event) {
        assert!(check(next, &changed).is_err(), "{path}");
        fields.insert(format!("event{path}"));
    }
    fields
}

#[test]
fn a_replayed_event_gives_the_exact_record_and_receipt() {
    let live = sandbox();
    let owner = live.owner.clone();
    let mut paused = live.clone();
    paused.lifecycle.home_recovery = paused.lifecycle.select_home_recovery().unwrap();
    paused.status = SandboxStatus::Paused;
    paused.runtime = None;
    let mut granted = paused.clone();
    let grant = granted
        .grant_service_access(&owner, &services(&["web", "api"]), LATER.into())
        .unwrap()
        .unwrap();
    let grant = SandboxEventKind::ServiceAccessGranted { grant };
    let mut revised = live.clone();
    let scope = revised
        .revise_live_service_access(&owner, &services(&["web", "api"]), LATER.into())
        .unwrap();
    let scope = SandboxEventKind::ServiceAccessRevised {
        scope: Box::new(scope),
    };
    for (original, next, event) in [(&paused, &granted, &grant), (&live, &revised, &scope)] {
        let fields = replay_refuses_every_change(original, next, event);
        for field in serde_json::to_value(next)
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
        {
            assert!(fields.contains(field), "no change of {field} was tried");
        }
        // The event of the other change does not explain this record.
        let other = if std::ptr::eq(event, &grant) {
            &scope
        } else {
            &grant
        };
        assert!(original
            .validate_service_access_transaction(next, other, LATER)
            .is_err());
        // Without an access event the services stay as they are.
        let created = SandboxEventKind::Created;
        assert!(original
            .validate_service_access_transaction(next, &created, LATER)
            .is_err());
        let mut renamed = original.clone();
        renamed.name = "renamed".into();
        assert_eq!(
            original.validate_service_access_transaction(&renamed, &created, LATER),
            Ok(())
        );
    }
}

#[test]
fn a_receipt_and_a_record_are_both_needed() {
    let live = sandbox();
    let owner = live.owner.clone();
    let mut paused = live.clone();
    paused.lifecycle.home_recovery = paused.lifecycle.select_home_recovery().unwrap();
    paused.status = SandboxStatus::Paused;
    paused.runtime = None;
    let mut granted = paused.clone();
    let grant = granted
        .grant_service_access(&owner, &services(&["web"]), LATER.into())
        .unwrap()
        .unwrap();
    let mut revised = live.clone();
    let scope = revised
        .revise_live_service_access(&owner, &services(&["web"]), LATER.into())
        .unwrap();
    let mut later_grant = grant.clone();
    later_grant.credential_generation_floor += 1;
    let mut later_scope = scope.clone();
    later_scope.revision += 1;
    for same_record in [false, true] {
        for (actual, stored) in [(&scope, &scope), (&scope, &later_scope)] {
            assert_eq!(
                access_replay_accepted(AccessReceipt::Revised { actual, stored }, same_record),
                same_record && actual == stored
            );
        }
        for actual in [None, Some(&grant), Some(&later_grant)] {
            let stored = &grant;
            assert_eq!(
                access_replay_accepted(AccessReceipt::Granted { actual, stored }, same_record),
                same_record && actual == Some(stored)
            );
        }
    }
    let refused = Err(SandboxModelError::invalid_value("sandbox.service_access"));
    let granted_event = |grant| SandboxEventKind::ServiceAccessGranted { grant };
    let revised_event = |scope| SandboxEventKind::ServiceAccessRevised {
        scope: Box::new(scope),
    };
    for (original, next, event, other_receipt) in [
        (
            &paused,
            &granted,
            granted_event(grant.clone()),
            granted_event(later_grant),
        ),
        (
            &live,
            &revised,
            revised_event(scope.clone()),
            revised_event(later_scope),
        ),
    ] {
        let check = |next: &Sandbox<Provider>, event: &SandboxEventKind| {
            original.validate_service_access_transaction(next, event, LATER)
        };
        let mut renamed = next.clone();
        renamed.name = "renamed".into();
        assert_eq!(check(next, &event), Ok(()));
        assert_eq!(check(next, &other_receipt), refused);
        assert_eq!(check(&renamed, &event), refused);
        assert_eq!(check(original, &event), refused);
    }
    // The services are held already, so the replay adds nothing and gives no grant.
    let event = granted_event(grant);
    let mut held = granted.clone();
    assert_eq!(
        held.grant_service_access(&owner, &services(&["web"]), LATER.into()),
        Ok(None)
    );
    assert_eq!(held, granted);
    assert_eq!(
        granted.validate_service_access_transaction(&granted, &event, LATER),
        refused
    );
    // A replay that fails keeps its own error.
    let mut unnamed = paused.clone();
    unnamed.name.clear();
    assert_eq!(
        unnamed.validate_service_access_transaction(&granted, &event, LATER),
        unnamed.validate()
    );
    assert_ne!(unnamed.validate(), refused);
}
