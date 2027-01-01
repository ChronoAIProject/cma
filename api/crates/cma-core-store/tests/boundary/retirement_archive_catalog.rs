use cma_core_store::retirement_archive::{
    catalog::{Catalog, CurrentCensus, Policy},
    catalog_rules::*,
    legacy_census, pre_backup_account_census, pre_backup_census, pre_resource_execution_census,
    pre_usage_capture_account_census, pre_usage_capture_backup_census, pre_usage_capture_census,
    REFUSED,
};
use layer3_adapter::permanent_custody::digest;

use super::retirement_archive_census::{manifest, row};

const AUDIT: &[(&str, Policy)] = &[
    ("sandboxes", Policy::Sandbox(&["_id"])),
    ("agents", Policy::Agent(&["agent_id"])),
    ("deployments", Policy::Independent),
    ("proofs", Policy::Independent),
];

fn catalog() -> Catalog<'static> {
    Catalog {
        audit: AUDIT,
        outside: &["notices"],
        deployment: &["deployments"],
        declared: &["notices", "agents", "deployments", "proofs", "sandboxes"],
        creation: "proofs",
    }
}

#[test]
fn every_policy_names_its_checks() {
    let none = PolicyChecks {
        budget_shapes: false,
        document_shapes: false,
        known_version: false,
        empty: false,
        independent: false,
    };
    let owned = PolicyChecks {
        known_version: true,
        ..none
    };
    for (policy, checks) in [
        (Policy::Sandbox(&["_id"]), owned),
        (Policy::Agent(&["_id"]), owned),
        (Policy::Command, owned),
        (Policy::Activity, owned),
        (
            Policy::Budget,
            PolicyChecks {
                budget_shapes: true,
                ..owned
            },
        ),
        (
            Policy::Documents,
            PolicyChecks {
                document_shapes: true,
                ..none
            },
        ),
        (
            Policy::Independent,
            PolicyChecks {
                independent: true,
                ..none
            },
        ),
        (
            Policy::Empty,
            PolicyChecks {
                empty: true,
                ..none
            },
        ),
    ] {
        assert_eq!(archive_policy_checks(policy), checks, "{policy:?}");
    }
}

#[test]
fn a_catalogue_names_every_declared_collection_once() {
    assert!(archive_catalog_complete(5, 4, 1, true, true));
    assert!(!archive_catalog_complete(4, 4, 1, true, true));
    assert!(!archive_catalog_complete(3, 4, 1, true, true));
    assert!(!archive_catalog_complete(5, 4, 1, false, true));
    assert!(!archive_catalog_complete(5, 4, 1, true, false));

    assert_eq!(catalog().validate(), Ok(()));
    for changed in [
        Catalog {
            outside: &["agents"],
            ..catalog()
        },
        Catalog {
            declared: &["agents", "sandboxes"],
            ..catalog()
        },
        Catalog {
            deployment: &["agents"],
            ..catalog()
        },
        Catalog {
            deployment: &["unknown"],
            ..catalog()
        },
    ] {
        assert_eq!(changed.validate(), Err(REFUSED));
    }
}

#[test]
fn a_manifest_leaves_out_evidence_and_foreign_collections() {
    assert!(archive_manifest_covers(false, false, false));
    assert!(!archive_manifest_covers(true, false, false));
    assert!(!archive_manifest_covers(false, true, false));
    assert!(!archive_manifest_covers(false, false, true));
    let names = catalog().manifest_collections();
    assert_eq!(names, ["agents", "sandboxes"]);
    assert_eq!(
        catalog().schema_sha256(&names),
        digest(
            b"archive-census-v2\n[(\"sandboxes\", Sandbox([\"_id\"])), (\"agents\", Agent([\"agent_id\"]))]\nagents\nsandboxes"
        )
    );
}

#[test]
fn a_name_is_found_at_its_first_place() {
    assert_eq!(archive_first_name(&["a", "b", "a"], "a"), Some(0));
    assert_eq!(archive_first_name(&["a", "b", "b"], "b"), Some(1));
    assert_eq!(archive_first_name(&["a", "b"], "c"), None);
    assert_eq!(archive_first_name(&[], "a"), None);

    assert!(matches!(
        catalog().policy("agents"),
        Ok(Policy::Agent(&["agent_id"]))
    ));
    assert_eq!(catalog().policy("notices").err(), Some(REFUSED));

    let census = CurrentCensus {
        schema_sha256: "current",
        collections: &["agents"],
    };
    assert_eq!(census.collections_of("current"), Ok(&["agents"][..]));
    assert_eq!(census.collections_of("unknown"), Err(REFUSED));
    for (version, collections) in [
        (
            pre_resource_execution_census::SHA256,
            pre_resource_execution_census::COLLECTIONS,
        ),
        (
            pre_usage_capture_census::SHA256,
            pre_usage_capture_census::COLLECTIONS,
        ),
        (
            pre_usage_capture_account_census::SHA256,
            pre_usage_capture_account_census::COLLECTIONS,
        ),
        (
            pre_usage_capture_backup_census::SHA256,
            pre_usage_capture_backup_census::COLLECTIONS,
        ),
        (pre_backup_census::SHA256, pre_backup_census::COLLECTIONS),
        (
            pre_backup_account_census::SHA256,
            pre_backup_account_census::COLLECTIONS,
        ),
        (legacy_census::SHA256, legacy_census::COLLECTIONS),
    ] {
        assert_eq!(census.collections_of(version), Ok(collections), "{version}");
    }
}

#[test]
fn every_collection_of_the_deployment_is_independent() {
    let (kept, owned) = (Some(Policy::Independent), Some(Policy::Empty));
    assert!(archive_deployment_independent(&[]));
    assert!(archive_deployment_independent(&[kept, kept]));
    for refused in [None, owned] {
        assert!(!archive_deployment_independent(&[refused]));
        assert!(!archive_deployment_independent(&[refused, kept]));
        assert!(!archive_deployment_independent(&[kept, refused]));
        assert!(!archive_deployment_independent(&[kept, refused, kept]));
    }
}

#[test]
fn every_record_of_the_census_is_compared() {
    assert!(archive_records_fit(&[]));
    assert!(archive_records_fit(&[true, true]));
    assert!(!archive_records_fit(&[false, true]));
    assert!(!archive_records_fit(&[true, false]));
    assert!(!archive_records_fit(&[true, false, true]));
}

#[test]
fn an_older_archive_is_compared_only_with_empty_newer_collections() {
    assert_eq!(archive_census_compare(false, true), CensusCompare::Refuse);
    assert_eq!(archive_census_compare(false, false), CensusCompare::Refuse);
    assert_eq!(archive_census_compare(true, true), CensusCompare::Whole);
    assert_eq!(archive_census_compare(true, false), CensusCompare::Reduce);

    let mut names = legacy_census::COLLECTIONS.to_vec();
    names.push("newer");
    let census = CurrentCensus {
        schema_sha256: "current",
        collections: &names,
    };
    let mut fresh = manifest(&names);
    fresh.schema_sha256 = "current".into();
    let mut old = manifest(legacy_census::COLLECTIONS);
    old.schema_sha256 = legacy_census::SHA256.into();

    assert_eq!(census.matches(&fresh, fresh.clone()), Ok(true));
    assert_eq!(census.matches(&old, fresh.clone()), Ok(true));
    assert_eq!(census.matches(&old, old.clone()), Err(REFUSED));

    let mut used = fresh.clone();
    used.database.pop();
    used.database
        .push(cma_core_store::retirement_archive::DatabaseRecord {
            documents: 1,
            ..row("newer")
        });
    assert_eq!(census.matches(&old, used), Ok(false));

    let mut changed = fresh.clone();
    changed.database[0].documents = 1;
    assert_eq!(census.matches(&fresh, changed.clone()), Ok(false));
    assert_eq!(census.matches(&old, changed), Ok(false));

    let mut missing = fresh;
    missing.database.pop();
    assert_eq!(census.matches(&old, missing), Err(REFUSED));
}

#[test]
fn only_the_sandbox_collection_is_special() {
    assert!(archive_sandbox_collection("sandboxes"));
    for other in ["sandbox", "agents", "Sandboxes", ""] {
        assert!(!archive_sandbox_collection(other), "{other}");
    }
}
