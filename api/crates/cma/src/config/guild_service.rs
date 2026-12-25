//! How this deployment reaches Guild: where its Guild is, and the service
//! account this service signs in as when it calls it. Read only when the
//! Guild runtime is switched on.
use super::guild_runtime::ENABLED;
use zeroize::Zeroizing;

/// Where the deployment's Guild is: its own address, or the address the
/// identity source's proxy gives it. A path is kept.
const URL: &str = "CHRONO_GUILD_URL";
/// The service account Guild knows this service's calls by.
const CLIENT_ID: &str = "CHRONO_GUILD_CLIENT_ID";
/// Read again when the client is built, and kept nowhere else.
const CLIENT_SECRET: &str = "CHRONO_GUILD_CLIENT_SECRET";
/// What the token is asked for. Each is sent only when set: left out, the
/// identity source gives what the account is allowed.
const TOKEN_SCOPE: &str = "CHRONO_GUILD_TOKEN_SCOPE";
const TOKEN_AUDIENCE: &str = "CHRONO_GUILD_TOKEN_AUDIENCE";
const MAX_ASK_BYTES: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GuildService {
    /// HTTPS, with no credentials, query or fragment.
    pub url: reqwest::Url,
    pub client_id: String,
    pub token_scope: Option<String>,
    pub token_audience: Option<String>,
}

fn address(raw: &str) -> Option<reqwest::Url> {
    let url = reqwest::Url::parse(raw.trim()).ok()?;
    let plain = url.scheme() == "https"
        && url.host_str().is_some_and(|host| !host.is_empty())
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none();
    plain.then_some(url)
}

/// A value that is there and holds something.
fn present(value: Option<String>) -> Option<String> {
    let value = value?;
    let held = value.trim();
    (!held.is_empty()).then(|| held.to_owned())
}

/// Scope names apart by single spaces, or one audience without any.
fn ask(value: &str, spaced: bool) -> bool {
    let word = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_graphic());
    value.len() <= MAX_ASK_BYTES
        && if spaced {
            value.split(' ').all(word)
        } else {
            word(value)
        }
}

/// The switch is on, so all of these have to be there and well formed:
/// without them nothing could be told to Guild, and a share listed there
/// under a mistaken address or account would never be taken back.
pub(super) fn from_lookup(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<GuildService, String> {
    // What was configured is never repeated in a refusal.
    let url = present(lookup(URL)?)
        .and_then(|url| address(&url))
        .ok_or_else(|| {
            format!(
                "{ENABLED} requires {URL}: an HTTPS address without credentials, query or fragment"
            )
        })?;
    let client_id = present(lookup(CLIENT_ID)?)
        .filter(|id| ask(id, false))
        .ok_or_else(|| format!("{ENABLED} requires {CLIENT_ID}"))?;
    if present(lookup(CLIENT_SECRET)?).is_none() {
        return Err(format!("{ENABLED} requires {CLIENT_SECRET}"));
    }
    let token_scope = present(lookup(TOKEN_SCOPE)?);
    if token_scope
        .as_deref()
        .is_some_and(|scope| !ask(scope, true))
    {
        return Err(format!(
            "{TOKEN_SCOPE} must be scope names with one space between them"
        ));
    }
    let token_audience = present(lookup(TOKEN_AUDIENCE)?);
    if token_audience
        .as_deref()
        .is_some_and(|audience| !ask(audience, false))
    {
        return Err(format!("{TOKEN_AUDIENCE} must be one audience"));
    }
    Ok(GuildService {
        url,
        client_id,
        token_scope,
        token_audience,
    })
}

/// The service account's secret as the process has it now, or nothing
/// when it is missing.
pub(crate) fn client_secret() -> Option<Zeroizing<String>> {
    let secret = Zeroizing::new(std::env::var(CLIENT_SECRET).ok()?);
    (!secret.trim().is_empty()).then_some(secret)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDRESS: &str = "https://guild.example/base";

    fn read(set: &[(&str, &str)]) -> Result<GuildService, String> {
        from_lookup(&mut |key| {
            let known = [URL, CLIENT_ID, CLIENT_SECRET, TOKEN_SCOPE, TOKEN_AUDIENCE];
            assert!(known.contains(&key), "unexpected configuration key {key}");
            let found = set.iter().find(|(name, _)| *name == key);
            Ok(found.map(|(_, value)| (*value).to_owned()))
        })
    }

    fn whole() -> Vec<(&'static str, &'static str)> {
        vec![
            (URL, ADDRESS),
            (CLIENT_ID, "synthetic-client"),
            (CLIENT_SECRET, "synthetic-value"),
        ]
    }

    #[test]
    fn guild_is_reached_over_https_as_a_service_account_that_is_all_there() {
        let read_whole = read(&whole()).unwrap();
        assert_eq!(read_whole.url.as_str(), ADDRESS);
        assert_eq!(read_whole.client_id, "synthetic-client");
        // Nothing is asked of the token unless it was configured.
        assert_eq!(
            (&read_whole.token_scope, &read_whole.token_audience),
            (&None, &None)
        );

        // Each of the three is named when it is missing or holds nothing.
        for missing in [URL, CLIENT_ID, CLIENT_SECRET] {
            for held in [None, Some(""), Some("  ")] {
                let mut set = whole();
                set.retain(|(name, _)| *name != missing);
                set.extend(held.map(|held| (missing, held)));
                let refusal = read(&set).unwrap_err();
                assert!(
                    refusal.contains(ENABLED) && refusal.contains(missing),
                    "{missing}"
                );
            }
        }
        // The address is HTTPS and nothing but an address.
        let wrong = [
            "http://guild.example",
            "guild.example",
            "ftp://guild.example",
            "https://",
            "https://someone@guild.example",
            "https://someone:synthetic@guild.example",
            "https://guild.example/?tenant=1",
            "https://guild.example/#top",
            "not an address",
        ];
        // A failure names the case and never what was configured.
        for (case, wrong) in wrong.into_iter().enumerate() {
            let mut set = whole();
            set[0] = (URL, wrong);
            let refusal = read(&set).unwrap_err();
            let named = refusal.contains(URL) && refusal.contains("HTTPS");
            assert!(named, "case {case}");
            // What was configured is never repeated.
            let repeated = refusal.contains(wrong) || refusal.contains("synthetic@");
            assert!(!repeated, "case {case}");
        }
        // The secret is checked for being there and is not kept.
        let shown = format!("{read_whole:?}");
        assert!(!shown.contains("synthetic-value"));
        let mut set = whole();
        set[1] = (CLIENT_ID, "two words");
        assert!(read(&set).unwrap_err().contains(CLIENT_ID));
    }

    #[test]
    fn what_the_token_is_asked_for_is_optional_and_well_formed() {
        let with = |name: &'static str, value: &'static str| {
            let mut set = whole();
            set.push((name, value));
            read(&set)
        };
        let scoped = with(TOKEN_SCOPE, " agents:manage runs:work ").unwrap();
        assert_eq!(
            scoped.token_scope.as_deref(),
            Some("agents:manage runs:work")
        );
        assert_eq!(scoped.token_audience, None);
        let aimed = with(TOKEN_AUDIENCE, "https://guild.example").unwrap();
        assert_eq!(
            aimed.token_audience.as_deref(),
            Some("https://guild.example")
        );
        // Set and holding nothing is the same as not set.
        for name in [TOKEN_SCOPE, TOKEN_AUDIENCE] {
            let unset = with(name, "  ").unwrap();
            assert_eq!((unset.token_scope, unset.token_audience), (None, None));
        }
        let long = "s".repeat(MAX_ASK_BYTES + 1).leak();
        for wrong in ["two  spaces", "line\nbreak", "tab\tbed", long] {
            let refusal = with(TOKEN_SCOPE, wrong).unwrap_err();
            assert!(refusal.contains(TOKEN_SCOPE) && !refusal.contains(wrong));
        }
        for wrong in ["two audiences", "line\nbreak", long] {
            let refusal = with(TOKEN_AUDIENCE, wrong).unwrap_err();
            assert!(refusal.contains(TOKEN_AUDIENCE) && !refusal.contains(wrong));
        }
    }
}
