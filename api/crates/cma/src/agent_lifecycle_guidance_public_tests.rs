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
fn managed_proxy_guidance_is_selected_without_changing_retained_revisions() {
    let instruction = "In a managed Sandbox, use the connected service's own identity operation through the CMA proxy when identity is required. Scoped Agent keys cannot verify a human session with `nyxid whoami`. Never run it, run or recommend `nyxid login`, or override the managed connection. When the service slug or grant is unknown, use `cma_access`'s `service_catalog_search` if available. Resolve the intended service's canonical slug and check whether it is already granted. For a missing grant, request that exact slug with `agent_key_scope_revision`. Never guess a slug or supply a human bearer token. For missing service access use CMA's native access request, wait for confirmation and recheck the service. If identity remains unverified, stop the protected operation and preserve the draft.";
    let proxy_instruction = r#"Use the connected operation or `nyxid proxy request <granted-slug> <path>` through CMA. Omit `--via-service` and `_nyxid_via` on every managed request, including identity, writes, pagination, readback and retries. Let the managed proxy resolve the connection. Verify the expected account and service identity before continuing. Stop if either is missing, ambiguous or mismatched. If CMA says "service connection selection is managed by the Sandbox", remove the selector and recheck identity on the same route. Resume only authorized work. Reconcile any pending or uncertain write before retrying."#;
    let anchor = "Use managed gh for private or authenticated access";
    let flags = |base: Option<&str>, public_reads: bool, alignment: bool| {
        crate::config::FeatureFlags::from_lookup(&mut |key| {
            Ok((base.is_some_and(|selector| key == selector)
                || (public_reads && key == PUBLIC_READS)
                || (alignment && key == "CHRONO_NATIVE_PREPARED_GUIDANCE_ALIGNMENT_ENABLED"))
                .then(|| "true".to_owned()))
        })
        .unwrap()
    };
    let selectors = [
        None,
        Some("CHRONO_AGENT_SESSION_GUIDANCE_V4_ENABLED"),
        Some("CHRONO_AGENT_SESSION_GUIDANCE_V5_ENABLED"),
        Some("CHRONO_AGENT_SESSION_GUIDANCE_V6_ENABLED"),
        Some("CHRONO_AGENT_SESSION_GUIDANCE_V7_ENABLED"),
        Some("CHRONO_AGENT_SESSION_GUIDANCE_V8_ENABLED"),
        Some("CHRONO_COMPUTER_RECOVERY_ENABLED"),
    ];
    for ((base, entry), revision) in selectors
        .into_iter()
        .zip(managed_guidance().iter().rev())
        .zip(26..=32)
    {
        let retained = entry.public_source.as_str();
        assert_eq!(prepared_revision(retained), Some(revision - 14));
        assert!(is_prepared_prompt(retained));
        let owner = "  Keep the original owner text.\n";
        let retained_prompt = compose_managed(Some(retained), owner);
        assert_eq!(split_managed(&retained_prompt), (Some(retained), owner));
        let admitted = retained.replacen(anchor, &format!("\n{instruction}\n\n{anchor}"), 1);
        assert_eq!(prepared_revision(&admitted), Some(revision));
        assert!(is_prepared_prompt(&admitted));
        assert_eq!(
            split_managed(&compose_managed(Some(&admitted), owner)),
            (Some(admitted.as_str()), owner)
        );

        for alignment in [false, true] {
            let disabled = flags(base, false, alignment);
            assert_eq!(configured_admission_instructions(&disabled), entry.existing);
            assert_eq!(
                prepared_admission_instructions(&disabled),
                if alignment {
                    entry.existing
                } else {
                    managed_v3()
                }
            );

            let enabled = flags(base, true, alignment);
            let fresh = configured_admission_instructions(&enabled);
            let prepared = prepared_admission_instructions(&enabled);
            assert_eq!(fresh, prepared);
            assert_eq!(fresh.matches(proxy_instruction).count(), 1);
            assert_eq!(fresh.matches(instruction).count(), 1, "revision {revision}");
            assert_eq!(
                fresh.replacen(&format!("{proxy_instruction}\n\n"), "", 1),
                admitted
            );
            assert!(fresh.contains(&format!("Avoid fetched installers, hooks, and implicit submodule setup.\n\n{instruction}\n\n{proxy_instruction}\n\n{anchor}")));
            assert_eq!(prepared_revision(fresh), Some(revision + 7));
            assert!(is_prepared_prompt(fresh));
            assert_eq!(
                split_managed(&compose_managed(Some(fresh), owner)),
                (Some(fresh), owner)
            );
        }
    }
}

#[test]
fn admitted_managed_identity_guidance_retains_its_original_revisions() {
    let original_instruction = "In a managed Sandbox, use the connected service's own identity operation through the CMA proxy when identity is required. Scoped Agent keys cannot verify a human session with `nyxid whoami`. Never run it, run or recommend `nyxid login`, or override the managed connection. For missing service access use CMA's native access request, wait for confirmation and recheck the service. If identity remains unverified, stop the protected operation and preserve the draft.";
    let anchor = "Use managed gh for private or authenticated access";
    let owner = "  Keep the original owner text.\n";

    for (entry, revision) in managed_guidance().iter().rev().zip(19..=25) {
        let admitted = entry.public_source.replacen(
            anchor,
            &format!("\n{original_instruction}\n\n{anchor}"),
            1,
        );
        let prompt = format!("{admitted}\n\n{owner}");
        assert_eq!(split_managed(&prompt), (Some(admitted.as_str()), owner));
        assert_eq!(prepared_revision(&admitted), Some(revision));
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
