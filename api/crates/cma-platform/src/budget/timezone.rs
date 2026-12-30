use std::collections::BTreeMap;
use std::sync::OnceLock;

use jiff::tz::{self, TimeZone, TimeZoneDatabase};

use crate::rules::budget_timezone_name_allowed;

// formal: blocked — Jiff's IANA timezone database supplies the accepted aliases and exact timezone value. | rules::budget_timezone_name_allowed
fn resolve_in(database: &TimeZoneDatabase, name: &str) -> Option<TimeZone> {
    if !budget_timezone_name_allowed(name.as_bytes()) {
        return None;
    }
    database.get(name).ok()
}

// formal: core — Resolve the supplied name against Jiff's existing timezone database. | rules::budget_timezone_name_allowed
pub(super) fn resolve(name: &str) -> Option<TimeZone> {
    resolve_in(tz::db(), name)
}

fn catalogue(database: &TimeZoneDatabase) -> Vec<String> {
    let mut names = BTreeMap::new();
    let available = database.available();
    for name in ["UTC", "Etc/Unknown"] {
        names.insert(name.to_ascii_lowercase(), name.to_owned());
    }
    for name in available {
        let name = name.as_str();
        if resolve_in(database, name).is_some() {
            names
                .entry(name.to_ascii_lowercase())
                .or_insert_with(|| name.to_owned());
        }
    }
    names.into_values().collect()
}

pub fn owner_day_timezones() -> &'static [String] {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES.get_or_init(|| catalogue(tz::db()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_projection(database: &TimeZoneDatabase, extra: &str) {
        let names = catalogue(database);
        assert!(names.iter().any(|name| name == extra));
        for name in ["UTC", "Etc/Unknown", extra] {
            assert!(resolve_in(database, &name.to_ascii_uppercase()).is_some());
            assert_eq!(
                names
                    .iter()
                    .filter(|item| item.eq_ignore_ascii_case(name))
                    .count(),
                1,
            );
        }
        for name in ["US/Pacific-New", " UTC", "UTC ", "+01:00", "Asia/Kolkata"] {
            assert!(resolve_in(database, name).is_none(), "{name}");
        }
        assert!(resolve_in(database, &"界".repeat(43)).is_none());
        assert!(resolve_in(database, &"A".repeat(129)).is_none());
        assert!(names
            .iter()
            .all(|name| resolve_in(database, name).is_some()));
    }

    #[test]
    fn catalogue_and_lookup_follow_the_selected_database() {
        let bundled = TimeZoneDatabase::bundled();
        check_projection(&bundled, "US/Pacific");
        assert!(resolve_in(&bundled, "Factory").is_some());

        // A minimal TZif v1 zone with one zero offset type and no transitions.
        let mut tzif = [0; 54];
        tzif[..4].copy_from_slice(b"TZif");
        tzif[39] = 1;
        tzif[43] = 4;
        tzif[50..].copy_from_slice(b"UTC\0");
        let root =
            std::env::temp_dir().join(format!("cma-budget-zoneinfo-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let zone = "SystemAlias";
        std::fs::write(root.join(zone), tzif).unwrap();
        let database = TimeZoneDatabase::from_dir(&root).unwrap();
        check_projection(&database, zone);
        assert!(resolve_in(&database, "US/Pacific").is_none());
        assert!(resolve_in(&bundled, zone).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
