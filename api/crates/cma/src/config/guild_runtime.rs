//! Guild runtime settings: whether this deployment takes the events of the
//! Guild workspaces its Agents are shared with and tells them of the
//! shares, the id Guild knows it by, the secrets the events' signatures
//! are checked with, and how Guild is reached.
use super::guild_service::{self, GuildService};
use crate::guild::{signing_keys_in, SigningKey};
use zeroize::Zeroizing;

pub(super) const ENABLED: &str = "CHRONO_GUILD_RUNTIME_ENABLED";
/// Whether shared Agents are listed at Guild as handing in the values a
/// work item asks for. Guild gives work that requires a value only to an
/// Agent listed so.
pub(super) const RESULT_VALUES: &str = "CHRONO_GUILD_RESULT_VALUES_ENABLED";
const SHARES: &str = "CHRONO_GUILD_SHARES_ENABLED";
/// The id Guild gave this service when it was registered there.
const RUNTIME_ID: &str = "CHRONO_GUILD_RUNTIME_ID";
/// The secrets Guild signs its deliveries with: one, or up to five while
/// one is being replaced, separated by white space or commas. Their form
/// is checked when configuration is read. The values are read again each
/// time a delivery is verified and are kept nowhere.
const SIGNING_SECRETS: &str = "CHRONO_GUILD_EVENT_SIGNING_SECRETS";

/// What this deployment is to Guild.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GuildRuntime {
    /// The id Guild knows this service by. An event about another
    /// runtime's agent, run or connection is not this service's to act on.
    pub runtime_id: String,
    /// Where Guild is and what this service calls it as.
    pub service: GuildService,
    /// Whether shared Agents are listed as handing in the values a work
    /// item asks for. Work that asks for values is done the same way
    /// either way: every replica of this version can finish what another
    /// one's listing brought in.
    pub result_values: bool,
}

/// Off unless configured. What the events are about are shares, so they
/// cannot be on while shares are off. They do not need launches: a share
/// whose launches are switched off still has to be told apart from one
/// that Guild stopped.
///
/// On, the id and the secrets have to be there and well formed, or every
/// delivery would be refused and Guild would suspend the connection after
/// a day. So does what Guild is called with.
pub(super) fn from_lookup(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    shares: bool,
) -> Result<Option<GuildRuntime>, String> {
    let result_values = super::features::flag(lookup, RESULT_VALUES)?;
    if !super::features::flag(lookup, ENABLED)? {
        // Nothing is listed with the runtime off, so nothing can be
        // listed that way.
        return match result_values {
            true => Err(format!("{RESULT_VALUES} requires {ENABLED}")),
            false => Ok(None),
        };
    }
    if !shares {
        return Err(format!("{ENABLED} requires {SHARES}"));
    }
    let runtime_id = lookup(RUNTIME_ID)?
        .map(|id| id.trim().to_owned())
        .filter(|id| layer2_core::guild_shares::work::work_event_text(id))
        .ok_or_else(|| format!("{ENABLED} requires {RUNTIME_ID}, an id as Guild writes one"))?;
    let secrets = lookup(SIGNING_SECRETS)?.map(Zeroizing::new);
    if secrets
        .and_then(|secrets| signing_keys_in(&secrets))
        .is_none()
    {
        // What was configured is never repeated.
        return Err(format!(
            "{ENABLED} requires {SIGNING_SECRETS}: one to five secrets, each whsec_ and base64"
        ));
    }
    let service = guild_service::from_lookup(lookup)?;
    Ok(Some(GuildRuntime {
        runtime_id,
        service,
        result_values,
    }))
}

/// The keys of the signing secrets as the process has them now, or nothing
/// when they are missing or not all well formed.
pub(crate) fn signing_keys() -> Option<Vec<SigningKey>> {
    let secrets = Zeroizing::new(std::env::var(SIGNING_SECRETS).ok()?);
    signing_keys_in(&secrets)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNTIME: &str = "rtm_01kd2yq6v8w3x5z7a9b1c2d3e9";

    /// A secret as Guild writes one.
    fn secret() -> String {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        format!("whsec_{}", STANDARD.encode([7; 32]))
    }

    fn read(
        shares: bool,
        enabled: Option<&str>,
        runtime_id: Option<&str>,
        secrets: Option<&str>,
    ) -> Result<Option<GuildRuntime>, String> {
        from_lookup(
            &mut |key| {
                Ok(match key {
                    ENABLED => enabled,
                    RESULT_VALUES => None,
                    RUNTIME_ID => runtime_id,
                    SIGNING_SECRETS => secrets,
                    "CHRONO_GUILD_URL" => Some("https://guild.example"),
                    "CHRONO_GUILD_CLIENT_ID" => Some("synthetic-client"),
                    "CHRONO_GUILD_CLIENT_SECRET" => Some("synthetic-value"),
                    "CHRONO_GUILD_TOKEN_SCOPE" | "CHRONO_GUILD_TOKEN_AUDIENCE" => None,
                    _ => panic!("unexpected configuration key {key}"),
                }
                .map(str::to_owned))
            },
            shares,
        )
    }

    #[test]
    fn the_guild_runtime_is_off_unless_configured_and_needs_shares_an_id_and_secrets() {
        let whole = secret();
        let secret = Some(whole.as_str());
        for shares in [false, true] {
            for off in [None, Some("false")] {
                // Off, nothing else is looked at.
                assert_eq!(read(shares, off, None, None), Ok(None));
                assert_eq!(read(shares, off, Some(RUNTIME), secret), Ok(None));
            }
        }
        let on = read(true, Some("true"), Some(RUNTIME), secret).unwrap();
        assert_eq!(on.unwrap().runtime_id, RUNTIME);
        // Space around the id is not part of it.
        let padded = format!(" {RUNTIME}\n");
        let on = read(true, Some("true"), Some(&padded), secret).unwrap();
        assert_eq!(on.unwrap().runtime_id, RUNTIME);
        // Two secrets while one is being replaced.
        let rotating = [whole.as_str(); 2].join(" ");
        let on = read(true, Some("true"), Some(RUNTIME), Some(&rotating));
        assert!(on.unwrap().is_some());

        let refusal = read(false, Some("true"), Some(RUNTIME), secret).unwrap_err();
        assert!(refusal.contains(ENABLED) && refusal.contains(SHARES));
        let long = "r".repeat(129);
        for missing in [
            None,
            Some(""),
            Some("  "),
            Some("rtm 1"),
            Some(long.as_str()),
        ] {
            let refusal = read(true, Some("true"), missing, secret).unwrap_err();
            assert!(refusal.contains(ENABLED) && refusal.contains(RUNTIME_ID));
        }
        let six = [whole.as_str(); 6].join(",");
        let bare = whole.trim_start_matches("whsec_");
        let broken = format!("{whole} whsec_!");
        for wrong in [
            None,
            Some(""),
            Some("  "),
            Some("not-a-secret"),
            Some(bare),
            Some(six.as_str()),
            Some(broken.as_str()),
        ] {
            let refusal = read(true, Some("true"), Some(RUNTIME), wrong).unwrap_err();
            assert!(refusal.contains(ENABLED) && refusal.contains(SIGNING_SECRETS));
            // What was configured is never repeated in the refusal.
            assert!(!refusal.contains(bare) && !refusal.contains("not-a-secret"));
        }
        let refusal = read(true, Some("yes"), Some(RUNTIME), secret).unwrap_err();
        assert!(refusal.contains(ENABLED));
    }
}
