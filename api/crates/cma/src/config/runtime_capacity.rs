//! Behavior-neutral defaults; activation values belong in the reviewed scale profile.
use layer3_adapter::agent_sandbox::RuntimeCapacityConfig;
use std::time::Duration;

pub(super) fn from_lookup(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<RuntimeCapacityConfig, String> {
    let request_limit = number(lookup, "CHRONO_RUNTIME_REQUEST_LIMIT", 32, 1, 4096)?;
    let default_request_reserve = RuntimeCapacityConfig::default_request_reserve_for(request_limit);
    let config = RuntimeCapacityConfig {
        stream_limit: number(lookup, "CHRONO_RUNTIME_STREAM_LIMIT", 64, 1, 4096)?,
        request_limit,
        stream_reserve: number(lookup, "CHRONO_RUNTIME_STREAM_RESERVE", 0, 0, 4095)?,
        request_reserve: number(
            lookup,
            "CHRONO_RUNTIME_REQUEST_RESERVE",
            default_request_reserve,
            0,
            4095,
        )?,
        native_http_session_limit: number(
            lookup,
            "CHRONO_RUNTIME_NATIVE_HTTP_SESSION_LIMIT",
            RuntimeCapacityConfig::NATIVE_HTTP_SESSION_LIMIT,
            RuntimeCapacityConfig::NATIVE_HTTP_SESSION_LIMIT,
            RuntimeCapacityConfig::MAX_NATIVE_HTTP_SESSIONS,
        )?,
        native_http_session_reserve: number(
            lookup,
            "CHRONO_RUNTIME_NATIVE_HTTP_SESSION_RESERVE",
            0,
            0,
            RuntimeCapacityConfig::NATIVE_HTTP_SESSION_LIMIT - 1,
        )?,
        request_queue_limit: number(lookup, "CHRONO_RUNTIME_REQUEST_QUEUE_LIMIT", 0, 0, 1024)?,
        request_queue_max_wait: Duration::from_millis(number(
            lookup,
            "CHRONO_RUNTIME_REQUEST_QUEUE_MAX_WAIT_MS",
            1000,
            1,
            60000,
        )? as u64),
    };
    config
        .validate()
        .map_err(|error| format!("CHRONO_RUNTIME capacity configuration: {error}"))
}

pub(super) fn number(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    key: &str,
    default: usize,
    min: usize,
    max: usize,
) -> Result<usize, String> {
    let Some(value) = lookup(key)? else {
        return Ok(default);
    };
    (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| value.parse::<usize>().ok())
        .flatten()
        .filter(|value| (min..=max).contains(value))
        .ok_or_else(|| format!("{key} must be an integer from {min} through {max}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_and_activation_are_explicit() {
        assert_eq!(
            from_lookup(&mut |_| Ok(None)).unwrap(),
            RuntimeCapacityConfig::default()
        );
        let config = from_lookup(&mut |key| {
            Ok(match key {
                "CHRONO_RUNTIME_STREAM_RESERVE" => Some("16".into()),
                "CHRONO_RUNTIME_REQUEST_RESERVE" => Some("8".into()),
                "CHRONO_RUNTIME_NATIVE_HTTP_SESSION_RESERVE" => Some("2".into()),
                "CHRONO_RUNTIME_REQUEST_QUEUE_LIMIT" => Some("64".into()),
                _ => None,
            })
        })
        .unwrap();
        assert_eq!(
            (config.usable_streams(), config.usable_requests()),
            (48, 24)
        );
        assert_eq!(config.request_queue_max_wait, Duration::from_secs(1));
        assert_eq!(config.native_http_session_reserve, 2);
        assert_eq!(
            from_lookup(&mut |key| Ok(
                (key == "CHRONO_RUNTIME_NATIVE_HTTP_SESSION_RESERVE").then(|| "15".into())
            ))
            .unwrap()
            .native_http_session_reserve,
            15
        );
    }
    #[test]
    fn physical_pool_expansion_respects_lower_explicit_operation_limits() {
        let config = from_lookup(&mut |key| {
            Ok(match key {
                "CHRONO_RUNTIME_STREAM_LIMIT" => Some("6".into()),
                "CHRONO_RUNTIME_STREAM_RESERVE" => Some("1".into()),
                "CHRONO_RUNTIME_REQUEST_LIMIT" => Some("4".into()),
                "CHRONO_RUNTIME_NATIVE_HTTP_SESSION_LIMIT" => Some("108".into()),
                _ => None,
            })
        })
        .unwrap();
        assert_eq!(config.native_http_session_limit, 108);
        assert_eq!((config.usable_streams(), config.usable_requests()), (5, 3));
    }

    #[test]
    fn invalid_config_fails_before_startup() {
        for key in [
            "CHRONO_RUNTIME_STREAM_LIMIT",
            "CHRONO_RUNTIME_REQUEST_LIMIT",
            "CHRONO_RUNTIME_STREAM_RESERVE",
            "CHRONO_RUNTIME_REQUEST_RESERVE",
            "CHRONO_RUNTIME_NATIVE_HTTP_SESSION_LIMIT",
            "CHRONO_RUNTIME_NATIVE_HTTP_SESSION_RESERVE",
            "CHRONO_RUNTIME_REQUEST_QUEUE_LIMIT",
            "CHRONO_RUNTIME_REQUEST_QUEUE_MAX_WAIT_MS",
        ] {
            for value in [
                "",
                "-1",
                "+1",
                " 1",
                "1 ",
                "1.5",
                "true",
                "9999999999999999999999999",
            ] {
                assert!(
                    from_lookup(&mut |name| Ok((name == key).then(|| value.into()))).is_err(),
                    "{key}={value}"
                );
            }
        }
        for (key, value) in [
            ("CHRONO_RUNTIME_STREAM_LIMIT", "0"),
            ("CHRONO_RUNTIME_REQUEST_LIMIT", "4097"),
            ("CHRONO_RUNTIME_STREAM_RESERVE", "64"),
            ("CHRONO_RUNTIME_REQUEST_RESERVE", "32"),
            ("CHRONO_RUNTIME_NATIVE_HTTP_SESSION_LIMIT", "15"),
            ("CHRONO_RUNTIME_NATIVE_HTTP_SESSION_LIMIT", "129"),
            ("CHRONO_RUNTIME_NATIVE_HTTP_SESSION_RESERVE", "16"),
            ("CHRONO_RUNTIME_REQUEST_QUEUE_LIMIT", "1025"),
            ("CHRONO_RUNTIME_REQUEST_QUEUE_MAX_WAIT_MS", "60001"),
            ("CHRONO_RUNTIME_REQUEST_QUEUE_MAX_WAIT_MS", "0"),
        ] {
            assert!(from_lookup(&mut |name| Ok((name == key).then(|| value.into()))).is_err());
        }
        assert!(from_lookup(&mut |_| Err("lookup failed".into())).is_err());
    }

    #[test]
    fn small_request_limits_with_omitted_reserve_remain_valid_and_reject_explicit_overflow() {
        for (limit, expected_reserve) in [(1, 0), (2, 1), (4, 1), (8, 2), (32, 8)] {
            let limit_text = limit.to_string();
            let config = from_lookup(&mut |key| {
                Ok((key == "CHRONO_RUNTIME_REQUEST_LIMIT").then(|| limit_text.clone()))
            })
            .unwrap_or_else(|err| panic!("limit={limit} should parse cleanly: {err}"));
            assert_eq!(config.request_limit, limit);
            assert_eq!(config.request_reserve, expected_reserve);
            assert!(config.usable_requests() >= 1);

            let explicit_zero = from_lookup(&mut |key| {
                Ok(match key {
                    "CHRONO_RUNTIME_REQUEST_LIMIT" => Some(limit_text.clone()),
                    "CHRONO_RUNTIME_REQUEST_RESERVE" => Some("0".into()),
                    _ => None,
                })
            })
            .unwrap_or_else(|err| panic!("limit={limit} reserve=0 should parse cleanly: {err}"));
            assert_eq!(explicit_zero.request_reserve, 0);

            let overflow = from_lookup(&mut |key| {
                Ok(match key {
                    "CHRONO_RUNTIME_REQUEST_LIMIT" => Some(limit_text.clone()),
                    "CHRONO_RUNTIME_REQUEST_RESERVE" => Some(limit_text.clone()),
                    _ => None,
                })
            });
            assert!(
                overflow.is_err(),
                "explicit reserve >= limit must fail for limit={limit}"
            );
        }
    }
}
