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
fn public_source_guidance_uses_non_api_urls_and_skips_refused_update_checks() {
    for entry in managed_guidance() {
        let guidance = &entry.public_source;
        let required = [
            "git clone https://github.com/<owner>/<repo>",
            "https://raw.githubusercontent.com/<owner>/<repo>/<ref>/<path>",
            "https://github.com/<owner>/<repo>/releases/latest",
            "Use only its HTTP 302 Location when it is the same HTTPS GitHub repository's /releases/tag/<tag> path.",
            "Stop latest-release discovery if the redirect is missing or unexpected. Do not parse the release page.",
            "https://github.com/<owner>/<repo>/releases/download/<tag>/<asset>",
            "Keep GitHub API checks on authenticated routes",
            "honor its existing gh auth gate and skip behavior",
            "Skip an optional update or version check if permission is missing, approval is required, it times out, or it returns HTTP 403 or 429.",
            "Continue with the installed version. Never prompt for GitHub authentication or retry through another route to complete that check.",
        ];
        for instruction in required {
            assert!(
                guidance.contains(instruction),
                "missing guidance: {instruction}"
            );
        }
        assert!(!guidance.to_ascii_lowercase().contains("api.github.com"));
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
