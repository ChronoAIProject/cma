use cma_usage::{
    report_owner_allocation::{
        owner_allocation_access, verify_allocation_coverage, verify_allocation_page,
    },
    sandbox_metrics::{cursor::Cursor, Metric, MetricsError, Order, Sort},
    ProjectionManifest,
};
use mongodb::bson::{doc, Document, RawDocumentBuf};

#[test]
fn committed_owner_page_checks_access_coverage_and_lookahead() {
    assert!(matches!(
        owner_allocation_access(false),
        Err(MetricsError::Forbidden)
    ));
    assert!(owner_allocation_access(true).is_ok());
    let coverage = doc! {"coverage": [{"members": 3_i64}]};
    verify_allocation_coverage(&coverage, Some(3)).unwrap();
    for expected in [Some(4), None] {
        assert!(matches!(
            verify_allocation_coverage(&coverage, expected),
            Err(MetricsError::Unavailable)
        ));
    }
    assert!(matches!(
        verify_allocation_coverage(&doc! {"coverage": [{"members": -1_i64}]}, Some(u64::MAX)),
        Err(MetricsError::Unavailable)
    ));
    let owners = [("a", 3.0), ("b", 2.0), ("c", 1.0)];
    let documents: Vec<_> = owners.iter().enumerate().map(|(rank, (owner, amount))| doc! {
        "generation":1_i64,"kind":"owner_allocation","metric":0_i64,"series":owner,
        "chunk":0_i64,"allocation_rank":rank as i64,"allocated_hours":amount,"sandbox_count":1_i64,"complete":true,
    }).collect();
    let raw: Vec<_> = documents
        .iter()
        .map(|doc| RawDocumentBuf::try_from(doc).unwrap())
        .collect();
    let bytes = raw.iter().map(|doc| doc.as_bytes().len() as i64).sum();
    let manifest = ProjectionManifest::build(1, &raw, bytes).unwrap();
    let manifest = ProjectionManifest::parse(1, &manifest).unwrap();
    let row = |index: usize| {
        doc! {"_id":owners[index].0,"allocated_hours":owners[index].1,
        "sandbox_count":1_i64,"complete":true,"projection_document":&documents[index]}
    };
    let response = |page: Vec<Document>| doc! {"page":page,"count":[{"total":3}],"identities":[{"_id":"a"},{"_id":"b"},{"_id":"c"}]};
    verify_allocation_page(
        &manifest,
        Metric::Cpu,
        None,
        1,
        &response(vec![row(0), row(1)]),
    )
    .unwrap();
    assert!(matches!(
        verify_allocation_page(&manifest, Metric::Cpu, None, 1, &response(vec![row(0)])),
        Err(MetricsError::Unavailable)
    ));
    let mut wrong_source = row(0);
    wrong_source
        .get_document_mut("projection_document")
        .unwrap()
        .insert("series", "b");
    assert!(matches!(
        verify_allocation_page(
            &manifest,
            Metric::Cpu,
            None,
            1,
            &response(vec![wrong_source, row(1)]),
        ),
        Err(MetricsError::Unavailable)
    ));
    let after = Cursor {
        principal: "fixture".into(),
        admin: true,
        filter_hash: String::new(),
        report_id: "fixture".into(),
        sort: Sort::AllocatedCpuCoreHours,
        order: Order::Desc,
        last_value: 3.0.into(),
        last_null: false,
        sandbox_id: "a".into(),
    };
    verify_allocation_page(
        &manifest,
        Metric::Cpu,
        Some(&after),
        1,
        &response(vec![row(1), row(2)]),
    )
    .unwrap();
    assert!(matches!(
        verify_allocation_page(
            &manifest,
            Metric::Cpu,
            Some(&after),
            1,
            &response(vec![row(2)])
        ),
        Err(MetricsError::Unavailable)
    ));
    let last = Cursor {
        last_value: 1.0.into(),
        sandbox_id: "c".into(),
        ..after
    };
    verify_allocation_page(&manifest, Metric::Cpu, Some(&last), 1, &response(vec![])).unwrap();
}

#[test]
fn amounts_preserve_finite_binary64_boundaries() {
    use cma_usage::{
        allocation_amount_bits, allocation_cursor_position, allocation_limit,
        allocation_member_matches, allocation_metric, allocation_rank,
    };

    for amount in [0.0_f64, -0.0, f64::from_bits(1), 1.5, f64::MAX] {
        assert_eq!(
            allocation_amount_bits(amount.to_bits()),
            Some(amount.to_bits())
        );
    }
    for amount in [
        -1.0_f64,
        -f64::from_bits(1),
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
    ] {
        assert_eq!(allocation_amount_bits(amount.to_bits()), None);
    }
    assert_eq!(allocation_cursor_position(&["b", "a", "a"], "a"), Some(1));
    assert_eq!(allocation_cursor_position(&["b", "a", "a"], "A"), None);
    assert_eq!(allocation_rank(40), Some(41));
    assert_eq!(allocation_rank(i64::MAX), None);
    assert_eq!(allocation_limit(None, None), Some(50));
    assert_eq!(allocation_limit(Some(200), Some(4096)), Some(200));
    assert_eq!(allocation_limit(Some(201), None), None);
    assert_eq!(allocation_limit(Some(200), Some(4097)), None);
    let cpu = allocation_metric(cma_usage::sandbox_metrics::Metric::Cpu);
    assert_eq!(
        (cpu.index, cpu.field, cpu.unit),
        (0, "cpu_core_hours", "core-hours")
    );
    let disk = allocation_metric(cma_usage::sandbox_metrics::Metric::Disk);
    assert_eq!(
        (disk.index, disk.field, disk.unit),
        (2, "disk_gib_hours", "GiB-hours")
    );
    assert!(allocation_member_matches("owner", Some("owner")));
    assert!(!allocation_member_matches("owner", Some("Owner")));
    assert!(!allocation_member_matches("owner", None));
    use cma_usage::{
        allocation_cursor_amount, allocation_page_length, allocation_rank_at, allocation_size,
    };
    assert!(allocation_size(3, 3));
    assert!(!allocation_size(3, 2));
    assert!(!allocation_size(3, 4));
    assert!(allocation_page_length(2, 4, 2));
    assert!(!allocation_page_length(2, 4, 3));
    assert!(allocation_cursor_amount(Some(0), 0));
    assert!(!allocation_cursor_amount(Some((-0.0_f64).to_bits()), 0));
    assert_eq!(allocation_rank_at(2, 3), Some(5));
    assert_eq!(allocation_rank_at(usize::MAX, 1), None);
}
