use metrics_exporter_prometheus::PrometheusBuilder;

/// Configure the Agent Manager request and store observation buckets.
// formal: blocked — Register literal bucket declarations with the external Prometheus builder. | observation_boundary::histogram_buckets_keep_the_observation_thresholds
pub fn configure(mut builder: PrometheusBuilder) -> Result<PrometheusBuilder, String> {
    builder = builder
        .set_buckets_for_metric(
            metrics_exporter_prometheus::Matcher::Full("cma_agent_output_mongo_commands".into()),
            &[0., 1., 2., 4., 6., 8., 16., 32., 64., 128., 256.],
        )
        .map_err(|error| error.to_string())?;
    builder = builder
        .set_buckets_for_metric(
            metrics_exporter_prometheus::Matcher::Full(
                "cma_agent_ownership_renewal_headroom_seconds".into(),
            ),
            &[
                0., 0.05, 0.1, 0.25, 0.5, 1., 2., 3., 5., 8., 10., 11., 12., 13., 14., 15.,
            ],
        )
        .map_err(|error| error.to_string())?;
    for name in [
        "cma_am_membership_renewal_seconds",
        "cma_am_membership_headroom_seconds",
    ] {
        builder = builder
            .set_buckets_for_metric(
                metrics_exporter_prometheus::Matcher::Full(name.into()),
                &[
                    0., 0.05, 0.1, 0.25, 0.5, 0.6, 1., 1.5, 2., 3., 3.6, 5., 10., 15.,
                ],
            )
            .map_err(|error| error.to_string())?;
    }
    // These thresholds distinguish #1787's sub-2 ms, 5 ms driver and 10 ms
    // section cases; the general request histogram starts too coarsely.
    for name in [
        "cma_agent_log_scan_longest_section_seconds",
        "cma_agent_log_scan_driver_poll_seconds",
    ] {
        builder = builder
            .set_buckets_for_metric(
                metrics_exporter_prometheus::Matcher::Full(name.into()),
                &[
                    0.00025, 0.0005, 0.001, 0.002, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.,
                    2., 5., 10.,
                ],
            )
            .map_err(|error| error.to_string())?;
    }
    Ok(builder)
}
