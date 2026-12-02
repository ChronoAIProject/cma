//! Optional provider identity pins for service authorization.
use url::Url;

#[derive(Clone, Debug)]
pub struct ServiceAuthorizationConfig {
    pub issuer: Url,
    pub api_origin: Url,
}

impl ServiceAuthorizationConfig {
    pub fn from_lookup(
        lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    ) -> Result<Option<Self>, String> {
        const ISSUER: &str = "CHRONO_SERVICE_AUTHORIZATION_ISSUER";
        const API_ORIGIN: &str = "CHRONO_SERVICE_AUTHORIZATION_API_ORIGIN";

        // A deployment without both pins can serve without recovery. Only
        // complete pins can participate in verifying a grant.
        let (Some(issuer), Some(api_origin)) = (lookup(ISSUER)?, lookup(API_ORIGIN)?) else {
            return Ok(None);
        };
        Ok(Some(Self {
            issuer: origin(ISSUER, &issuer)?,
            api_origin: origin(API_ORIGIN, &api_origin)?,
        }))
    }
}

fn origin(key: &str, value: &str) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|_| format!("{key} must be an HTTPS origin"))?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(format!("{key} must be an HTTPS origin"));
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_or_partial_pins_leave_service_authorization_unsupported() {
        for (issuer, api_origin) in [
            (None, None),
            (Some("https://issuer.example"), None),
            (None, Some("https://api.example")),
        ] {
            assert!(ServiceAuthorizationConfig::from_lookup(&mut |key| Ok(
                if key.ends_with("ISSUER") {
                    issuer
                } else {
                    api_origin
                }
                .map(str::to_owned)
            ))
            .unwrap()
            .is_none());
        }
    }

    #[test]
    fn complete_pins_require_canonical_https_origins() {
        for invalid in [
            "",
            "http://identity.example",
            "https://user@identity.example",
            "https://identity.example/path",
            "https://identity.example?query",
            "https://identity.example#fragment",
        ] {
            for invalid_pin in ["ISSUER", "API_ORIGIN"] {
                assert!(ServiceAuthorizationConfig::from_lookup(&mut |key| Ok(Some(
                    if key.ends_with(invalid_pin) {
                        invalid
                    } else {
                        "https://identity.example"
                    }
                    .to_owned()
                )))
                .is_err());
            }
        }
        let config = ServiceAuthorizationConfig::from_lookup(&mut |key| {
            Ok(Some(if key.ends_with("ISSUER") {
                "https://issuer.example".into()
            } else {
                "https://api.example".into()
            }))
        })
        .unwrap()
        .unwrap();
        assert_ne!(config.issuer, config.api_origin);
    }
}
