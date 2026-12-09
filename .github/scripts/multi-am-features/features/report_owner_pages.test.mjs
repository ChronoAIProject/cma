import test from 'node:test';
import assert from 'node:assert/strict';
import {reportOwnerPages} from './report_owner_pages.mjs';
import {ownerPagesFixture} from './report_owner_pages.fixture.mjs';

for (const iteration of [1, 2, 3]) test(`owner search reconciles both managers with the frozen cohort, iteration ${iteration}`, async () => {
  const f = ownerPagesFixture();
  await reportOwnerPages(f.matrix, iteration, f.report);
  assert.equal(f.rows[0].verdict, 'PASS');
  assert.equal(f.rows[0].iteration, iteration);
  assert.equal(f.submitted(), 0, 'reuse the completed report without submitting another command');
  for (const am of ['a', 'b']) {
    const reads = f.requests.filter(r => r.am === am && r.role === 'admin');
    assert.ok(reads.some(r => r.route.includes('owners?') && r.route.includes('cursor=')));
    assert.ok(reads.some(r => r.route.includes('sandboxes?') && r.route.includes('cursor=')));
    const receipts = f.rows[0].requests.filter(r => r.am === am && r.report_sha256);
    assert.ok(receipts.length >= 8);
    assert.ok(receipts.every(r => /^[a-f0-9]{64}$/.test(r.report_sha256) && r.report_as_of === 20));
    assert.ok(receipts.some(r => r.report_page_index > 0));
  }
  assert.ok(f.requests.every(r => r.method === 'GET'));
});

for (const [fault, code] of [
  ['pending', 'completed_fixture'], ['incomplete', 'completed_fixture'], ['changedScope', 'snapshot_changed'],
  ['finalSnapshot', 'final_snapshot_changed'], ['changedAsOf', 'cohort_metadata_changed'],
  ['changedCount', 'cohort_metadata_changed'], ['missingSandbox', 'cohort_incomplete'],
  ['duplicateSandbox', 'duplicate_or_missing_identity'], ['ownerless', 'cohort_owner_missing'],
  ['missingOwner', 'frozen_cohort_mismatch'], ['extraOwner', 'frozen_cohort_mismatch'],
  ['duplicateOwner', 'duplicate_or_missing_identity'], ['outOfOrder', 'frozen_cohort_mismatch'],
  ['ignoreSearch', 'search_mismatch'], ['searchOmission', 'search_incomplete'],
  ['wrongReport', 'page_shape'], ['oversize', 'page_shape'], ['stalledCursor', 'cursor_stalled'],
  ['emptyContinuation', 'cursor_stalled'], ['unbounded', 'page_budget_exhausted'],
  ['peerCohort', 'peer_cohort_mismatch'], ['missingRequest', 'request_identity_missing'],
  ['denialLeaks', 'refusal_disclosed_or_untyped'], ['untypedInvalid', 'refusal_disclosed_or_untyped'],
  ['authorizedUser', 'unexpected_http_200'], ['acceptInvalid', 'unexpected_http_200'],
]) test(`owner pages reject ${fault}`, async () => {
  const f = ownerPagesFixture({[fault]: true});
  await assert.rejects(reportOwnerPages(f.matrix, 1, f.report), new RegExp(code));
  assert.equal(f.rows[0].verdict, 'FAIL');
  assert.equal(f.submitted(), 0);
});

test('a failed page preserves the original failure without retrying or rebuilding the report', async () => {
  const f = ownerPagesFixture({readFails: true});
  await assert.rejects(reportOwnerPages(f.matrix, 1, f.report), error => error === f.error);
  assert.equal(f.requests.filter(r => r.role === 'admin' && r.route.includes('/owners?')).length, 1);
  assert.equal(f.submitted(), 0);
  assert.equal(f.rows[0].verdict, 'FAIL');
});

test('the existing usage entry records the new case separately and reuses its completed report', async () => {
  const f = ownerPagesFixture();
  await f.matrix.usage(1);
  assert.deepEqual(f.rows.map(row => row.feature),
    ['admin_usage_24h', 'report_owner_pages', 'admin_usage_7d', 'admin_usage_30d']);
  assert.ok(f.rows.every(row => row.verdict === 'PASS'));
  assert.equal(f.submitted(), 3, 'keep the original three report submissions');
  assert.equal(f.matrix.current, null);
});

test('an uncertain report submission is not replayed and cannot produce an owner-page PASS', async () => {
  const f = ownerPagesFixture({lostSubmission: true});
  await assert.rejects(f.matrix.usage(1), error => error === f.error);
  assert.equal(f.submitted(), 1);
  assert.deepEqual(f.rows.map(row => [row.feature, row.verdict]), [['admin_usage_24h', 'FAIL']]);
});
