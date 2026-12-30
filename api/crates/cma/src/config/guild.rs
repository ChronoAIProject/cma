//! What a deployment sets about its Agents' work for Guild workspaces:
//! launches under a grant, the identity source's account events that end
//! grants, and the events of the workspaces themselves.
use super::{guild_launch, guild_runtime, identity_events};
use cma_trigger::guild_shares::launch::GuildLaunchPolicy;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GuildConfig {
    pub launch: GuildLaunchPolicy,
    /// How long a turn begun under a launch grant may wait for one approval.
    pub launch_approval_wait: Option<std::time::Duration>,
    /// Whether the identity source's signed account events are taken and
    /// acted on. Their signing secret is not kept here.
    pub identity_events: bool,
    /// Set when Guild's signed events are taken and Guild is told of the
    /// shares. No secret is kept here.
    pub runtime: Option<guild_runtime::GuildRuntime>,
}

pub(super) fn from_lookup(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    shares: bool,
) -> Result<GuildConfig, String> {
    let launch = guild_launch::from_lookup(lookup, shares)?;
    let launch_approval_wait = guild_launch::approval_wait(lookup, launch.enabled)?;
    let identity_events = identity_events::from_lookup(lookup, shares, launch.enabled)?;
    let runtime = guild_runtime::from_lookup(lookup, shares)?;
    Ok(GuildConfig {
        launch,
        launch_approval_wait,
        identity_events,
        runtime,
    })
}

#[cfg(test)]
mod tests {
    use crate::config::test_fixture::configured;

    #[test]
    fn the_guild_runtime_is_off_unless_configured_and_needs_guild_shares() {
        let key = "CHRONO_GUILD_RUNTIME_ENABLED";
        let shares = "CHRONO_GUILD_SHARES_ENABLED";
        let id = "CHRONO_GUILD_RUNTIME_ID";
        let secrets = "CHRONO_GUILD_EVENT_SIGNING_SECRETS";
        let runtime = "rtm_01kd2yq6v8w3x5z7a9b1c2d3e9";
        let secret = {
            use base64::{engine::general_purpose::STANDARD, Engine as _};
            format!("whsec_{}", STANDARD.encode([7; 32]))
        };
        let secret = secret.as_str();
        for off in [
            vec![],
            vec![(key, "false")],
            vec![(shares, "true")],
            // An id and secrets alone switch nothing on.
            vec![(shares, "true"), (id, runtime), (secrets, secret)],
        ] {
            assert_eq!(configured(&off).unwrap().guild.runtime, None);
        }
        // On without launches and without the identity source's events.
        let url = "CHRONO_GUILD_URL";
        let (client, client_secret) = ("CHRONO_GUILD_CLIENT_ID", "CHRONO_GUILD_CLIENT_SECRET");
        let whole = [
            (shares, "true"),
            (id, runtime),
            (secrets, secret),
            (url, "https://guild.example/"),
            (client, "synthetic-client"),
            (client_secret, "synthetic-value"),
        ];
        let with = |name, value| {
            let mut set = vec![(name, value)];
            set.extend(whole);
            set
        };
        let on = configured(&with(key, "true")).unwrap();
        let taken = on.guild.runtime.as_ref().unwrap();
        assert_eq!(taken.runtime_id, runtime);
        assert_eq!(taken.service.url.as_str(), "https://guild.example/");
        assert_eq!(taken.service.client_id, "synthetic-client");
        assert!(!on.guild.launch.enabled && !on.guild.identity_events);
        let bundled = format!("{key}=true");
        let on = configured(&with("CHRONO_FEATURE_SWITCHES", bundled.as_str()));
        assert!(on.unwrap().guild.runtime.is_some());

        // Each thing it needs is named when it is missing.
        let needed = [shares, id, secrets, url, client, client_secret];
        for (case, missing) in needed.into_iter().enumerate() {
            let mut set = with(key, "true");
            set.retain(|(name, _)| *name != missing);
            let error = configured(&set).unwrap_err();
            assert!(error.contains(key) && error.contains(missing), "{case}");
        }
        // What the secrets are never appears in a refusal.
        let bare = secret.trim_start_matches("whsec_");
        let set = [
            (key, "true"),
            (shares, "true"),
            (id, runtime),
            (secrets, bare),
        ];
        let error = configured(&set).unwrap_err();
        // Nor in this test's own failure, which says nothing of the refusal.
        assert!(error.contains(secrets) && !error.contains(bare));
        // Guild is not called over anything but HTTPS.
        let mut plain = with(key, "true");
        plain.retain(|(name, _)| *name != url);
        plain.push((url, "http://guild.example/"));
        let error = configured(&plain).unwrap_err();
        assert!(error.contains(url) && error.contains("HTTPS"));
    }

    #[test]
    fn listing_agents_as_handing_in_values_is_off_unless_configured_and_needs_the_guild_runtime() {
        let key = "CHRONO_GUILD_RESULT_VALUES_ENABLED";
        let runtime = "CHRONO_GUILD_RUNTIME_ENABLED";
        let signing = {
            use base64::{engine::general_purpose::STANDARD, Engine as _};
            format!("whsec_{}", STANDARD.encode([7; 32]))
        };
        let on = [
            (runtime, "true"),
            ("CHRONO_GUILD_SHARES_ENABLED", "true"),
            ("CHRONO_GUILD_RUNTIME_ID", "rtm_01kd2yq6v8w3x5z7a9b1c2d3e9"),
            ("CHRONO_GUILD_EVENT_SIGNING_SECRETS", signing.as_str()),
            ("CHRONO_GUILD_URL", "https://guild.example/"),
            ("CHRONO_GUILD_CLIENT_ID", "synthetic-client"),
            ("CHRONO_GUILD_CLIENT_SECRET", "synthetic-value"),
        ];
        let with = |value: Option<&'static str>| {
            let mut set = on.to_vec();
            set.extend(value.map(|value| (key, value)));
            configured(&set)
                .unwrap()
                .guild
                .runtime
                .unwrap()
                .result_values
        };
        // The runtime on says nothing of it.
        assert!(!with(None) && !with(Some("false")));
        assert!(with(Some("true")));

        // Nothing is listed with the runtime off, so it cannot be on then.
        assert_eq!(configured(&[(key, "false")]).unwrap().guild.runtime, None);
        let error = configured(&[(key, "true")]).unwrap_err();
        assert!(error.contains(key) && error.contains(runtime));
    }
}
