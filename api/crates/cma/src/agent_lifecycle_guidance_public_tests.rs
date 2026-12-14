use super::*;

const PUBLIC_READS: &str = "CHRONO_PUBLIC_GITHUB_READS_V1_ENABLED";

#[test]
fn public_github_guidance_is_selected_for_fresh_and_prepared_admission() {
    let flags = |enabled: Option<&str>, browser: bool| {
        crate::config::FeatureFlags::from_lookup(&mut |key| {
            Ok(match key {
                PUBLIC_READS => enabled.map(str::to_owned),
                "CHRONO_COMPUTER_RECOVERY_ENABLED" if browser => Some("true".into()),
                _ => None,
            })
        })
        .unwrap()
    };

    for disabled in [None, Some("false")] {
        let flags = flags(disabled, false);
        assert_eq!(configured_admission_instructions(&flags), managed_v3());
        assert_eq!(prepared_admission_instructions(&flags), managed_v3());
    }

    for browser in [false, true] {
        let flags = flags(Some("true"), browser);
        let guidance = configured_admission_instructions(&flags);
        assert!(
            guidance.contains("anonymous HTTPS Git or curl"),
            "public sources should use anonymous HTTPS"
        );
        assert!(guidance.contains("managed gh for private or authenticated access"));
        assert!(guidance.contains("current Agent's skill directory"));
        assert!(guidance.contains(MEMORY_V1));
        assert!(guidance.contains(DOCUMENTS_V1));
        assert_eq!(guidance.contains(BROWSER_RECOVERY_V1), browser);
        assert!(!guidance.contains(GITHUB_API_V1));
        if browser {
            assert!(guidance.contains(CATALOG_SERVICE_RECOVERY_V1));
            assert!(!guidance.contains(MANUAL_SERVICE_RECOVERY_V1));
            assert!(managed_v9().contains(MANUAL_SERVICE_RECOVERY_V1));
        }
        assert_eq!(prepared_admission_instructions(&flags), guidance);
        assert!(is_prepared_prompt(guidance));

        let owner = "  Preserve my instructions.\n";
        let composed = compose_managed(Some(guidance), owner);
        assert_eq!(split_managed(&composed), (Some(guidance), owner));
    }
}

#[test]
fn public_source_variants_keep_distinct_prepared_identities_and_owner_bytes() {
    for entry in managed_guidance() {
        let public = entry.public_source.as_str();
        assert_eq!(
            public,
            entry
                .existing
                .replacen(GITHUB_API_V1, PUBLIC_GITHUB_SOURCE_V1, 1)
                .replacen(MANUAL_SERVICE_RECOVERY_V1, CATALOG_SERVICE_RECOVERY_V1, 1),
        );
        assert_eq!(
            prepared_revision(entry.existing),
            Some(entry.existing_revision)
        );
        assert_eq!(prepared_revision(public), Some(entry.existing_revision + 7));
        let owner = "  Owner instructions.\n";
        for guidance in [entry.existing, public] {
            let composed = compose_managed(Some(guidance), owner);
            assert_eq!(split_managed(&composed), (Some(guidance), owner));
        }
    }
}
