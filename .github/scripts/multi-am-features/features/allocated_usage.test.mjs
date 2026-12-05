import test from 'node:test';
import assert from 'node:assert/strict';
import {allocatedUsage} from './allocated_usage.mjs';
import {allocatedUsageFixture} from './allocated_usage.fixture.mjs';

for (const iteration of [1, 2, 3]) test(`allocated totals reconcile moving timestamps and retained disk, iteration ${iteration}`, async () => {
  const f = allocatedUsageFixture();
  await allocatedUsage(f.matrix, iteration);
  assert.equal(f.rows[0].verdict, 'PASS');
  assert.equal(f.rows[0].iteration, iteration);
  for (const am of ['a', 'b']) {
    assert.ok(f.requests.some(row => row.am === am && row.route.includes('cursor=')));
    assert.ok(f.requests.some(row => row.am === am && row.route.includes('owner=owner-a') && row.route.includes('cursor=')));
    assert.ok(f.requests.some(row => row.am === am && row.role === 'user' && row.route.includes('cursor=')));
    const evidence = f.rows[0].requests.filter(row => row.am === am && row.usage_observation_sha256);
    assert.ok(evidence.length >= 10);
    assert.ok(new Set(evidence.map(row => row.usage_as_of)).size > 1);
    assert.ok(evidence.every(row => /^[a-f0-9]{64}$/.test(row.usage_observation_sha256)));
  }
  assert.ok(f.requests.every(row => row.method === 'GET' && !row.route.includes('/metrics')));
});

test('a stable timestamp also reconciles without inventing additional resource time', async () => {
  const f = allocatedUsageFixture({fixedTime: true});
  await allocatedUsage(f.matrix, 1);
  assert.equal(f.rows[0].verdict, 'PASS');
});

for (const [fault, code] of [
  ['missingRow', 'summary_counts_mismatch'], ['duplicateRow', 'duplicate_identity'],
  ['ownerLeak', 'owner_filter_mismatch'], ['peerIdentity', 'peer_cohort_mismatch'],
  ['filteredIdentity', 'filtered_cohort_mismatch'], ['badRow', 'row_invalid'],
  ['idleCompute', 'idle_compute'], ['futureRow', 'future_row'], ['badRaw', 'raw_totals_invalid'],
  ['unsafeRaw', 'raw_totals_invalid'], ['overflow', 'projection_overflow'], ['badUnits', 'unit_conversion_mismatch'],
  ['oversize', 'page_invalid'], ['stalled', 'cursor_stalled'], ['emptyContinuation', 'cursor_stalled'],
  ['unbounded', 'page_budget_exhausted'], ['oldPage', 'page_invalid'],
  ['badTotal', 'summary_totals_mismatch'], ['changedCount', 'cohort_changed'],
  ['runningCount', 'summary_counts_mismatch'], ['incompleteCount', 'summary_counts_mismatch'],
  ['trackingTime', 'summary_counts_mismatch'], ['measuredSummary', 'summary_invalid'],
  ['missingRequest', 'request_identity_missing'], ['denialLeaks', 'denial_disclosed_or_untyped'],
  ['untypedDenial', 'denial_disclosed_or_untyped'], ['authorizedUser', 'unexpected_http_200'],
  ['untypedInvalid', 'invalid_page_untyped'],
]) test(`allocated usage rejects ${fault}`, async () => {
  const f = allocatedUsageFixture({[fault]: true});
  await assert.rejects(allocatedUsage(f.matrix, 1), new RegExp(code));
  assert.equal(f.rows[0].verdict, 'FAIL');
});

test('a failed allocation page is retained without retry or measured-report fallback', async () => {
  const f = allocatedUsageFixture({readFails: true});
  await assert.rejects(allocatedUsage(f.matrix, 1), error => error === f.error);
  assert.equal(f.requests.filter(row => row.role === 'admin' && row.route.includes('/usage/sandboxes')).length, 1);
  assert.ok(f.requests.every(row => row.method === 'GET' && !row.route.includes('/metrics')));
  assert.equal(f.rows[0].verdict, 'FAIL');
});

test('the existing read entry records allocation reconciliation as a separate case', async () => {
  const f = allocatedUsageFixture();
  await f.matrix.reads(1);
  assert.equal(f.rows.at(-1).feature, 'allocated_usage_reconciliation');
  assert.ok(f.rows.every(row => row.verdict === 'PASS'));
  assert.equal(f.matrix.current, null);
});
