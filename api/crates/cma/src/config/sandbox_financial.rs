use reqwest::Url;

use super::SandboxBillingConfig;

const STANDING: &str = "CHRONO_NYXID_SANDBOX_STANDING_ENABLED";
const ENFORCEMENT: &str = "CHRONO_SANDBOX_FINANCIAL_ENFORCEMENT_ENABLED";

#[derive(Clone)]
pub(crate) struct SandboxFinancialConfig {
    pub producer: SandboxBillingConfig,
    pub issuer: String,
    pub checkout_base: Url,
    pub return_url: Url,
    pub enforce: bool,
}

impl SandboxFinancialConfig {
    pub(super) fn from_lookup(
        lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
        public_url: &str,
        checkout: Option<&str>,
        issuer: Option<&str>,
    ) -> Result<Option<Self>, String> {
        let enabled = switch(lookup, STANDING)?;
        let enforce = switch(lookup, ENFORCEMENT)?;
        if !enabled {
            return if enforce {
                Err(format!("{ENFORCEMENT} requires {STANDING}"))
            } else {
                Ok(None)
            };
        }
        if enforce {
            for name in [
                "CHRONO_SANDBOX_USAGE_CAPTURE_ENABLED",
                "CHRONO_SANDBOX_USAGE_EXPORT_ENABLED",
                "CHRONO_SANDBOX_USAGE_COMPLETENESS_ENABLED",
            ] {
                if !switch(lookup, name)? {
                    return Err(format!("{ENFORCEMENT} requires {name}"));
                }
            }
            for name in [
                "CHRONO_USAGE_BILLING_ENABLED",
                "CHRONO_NYXID_SANDBOX_BILLING_ENABLED",
            ] {
                if switch(lookup, name)? {
                    return Err(format!("{ENFORCEMENT} requires {name}=false"));
                }
            }
        }
        let producer = SandboxBillingConfig::connection(lookup)?;
        if producer.client_credentials.is_none() {
            return Err("Sandbox standing requires separate OAuth producer scope".into());
        }
        let issuer = issuer.ok_or("Sandbox standing requires the verified owner issuer")?;
        validate_https(issuer)?;
        let checkout_base =
            validate_https(checkout.ok_or("Sandbox standing requires the NyxID public origin")?)?;
        let return_url = validate_https(public_url)?
            .join("/usage?billing_return=1")
            .map_err(|_| "invalid Sandbox billing return URL")?;
        Ok(Some(Self {
            producer,
            issuer: issuer.to_owned(),
            checkout_base,
            return_url,
            enforce,
        }))
    }
}

fn switch(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    name: &str,
) -> Result<bool, String> {
    match lookup(name)?.as_deref() {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        _ => Err(format!("{name} must be true or false")),
    }
}

fn validate_https(value: &str) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|_| "invalid Sandbox standing HTTPS URL")?;
    if url.scheme() != "https"
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("invalid Sandbox standing HTTPS URL".into());
    }
    Ok(url)
}
