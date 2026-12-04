//! Required provider identity pins for execution service authorization.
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

        let issuer = lookup(ISSUER)?.ok_or_else(|| required_pin(ISSUER))?;
        let issuer = origin(ISSUER, &issuer)?;
        let api_origin = lookup(API_ORIGIN)?.ok_or_else(|| required_pin(API_ORIGIN))?;
        Ok(Some(Self {
            issuer,
            api_origin: origin(API_ORIGIN, &api_origin)?,
        }))
    }
}

fn required_pin(key: &str) -> String {
    format!("{key} is required when service authorization is enabled")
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
    fn absent_or_partial_pins_reject_service_authorization_configuration() {
        for (issuer, api_origin, missing_pin) in [
            (None, None, "ISSUER"),
            (Some("https://issuer.example"), None, "API_ORIGIN"),
            (None, Some("https://api.example"), "ISSUER"),
        ] {
            let error = ServiceAuthorizationConfig::from_lookup(&mut |key| {
                Ok(if key.ends_with("ISSUER") {
                    issuer
                } else {
                    api_origin
                }
                .map(str::to_owned))
            })
            .unwrap_err();
            assert_eq!(
                error,
                format!("CHRONO_SERVICE_AUTHORIZATION_{missing_pin} is required when service authorization is enabled")
            );
        }
    }

    #[test]
    fn issuer_validation_precedes_api_origin_lookup() {
        for (issuer, expected) in [
            (Ok(None), "CHRONO_SERVICE_AUTHORIZATION_ISSUER is required when service authorization is enabled"),
            (Ok(Some("invalid".into())), "CHRONO_SERVICE_AUTHORIZATION_ISSUER must be an HTTPS origin"),
            (Err("issuer lookup failed".to_owned()), "issuer lookup failed"),
        ] {
            let error = ServiceAuthorizationConfig::from_lookup(&mut |key| {
                assert_eq!(key, "CHRONO_SERVICE_AUTHORIZATION_ISSUER");
                issuer.clone()
            })
            .unwrap_err();
            assert_eq!(error, expected);
        }

        let error = ServiceAuthorizationConfig::from_lookup(&mut |key| {
            if key.ends_with("ISSUER") {
                Ok(Some("https://issuer.example".into()))
            } else {
                Err("API origin lookup failed".into())
            }
        })
        .unwrap_err();
        assert_eq!(error, "API origin lookup failed");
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
