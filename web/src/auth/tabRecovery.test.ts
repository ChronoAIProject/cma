import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { clearSignedOutTab, retainVerifiedTabOwner } from './tabRecovery';
import { documentDraft, retainDocumentDraft } from '../state/documents';
import { entryFor } from '../data/reportCache';
import { metricsClient, reportFixture } from '../usage/metrics/testFixtures';
import { tabStorage } from '../state/persisted';

const records = ['cma:fixture-recovery', 'cma.fixture-recovery', 'cma-fixture-recovery'];
const draft = { title: 'Fixture', markdown: 'Fixture text', sourceRevision: 1 };

beforeEach(() => clearSignedOutTab());
afterEach(() => {
  vi.restoreAllMocks();
  clearSignedOutTab();
});

it('cleans application-owned tab records at confirmed sign-out', () => {
  retainVerifiedTabOwner('fixture-owner');
  for (const key of records) sessionStorage.setItem(key, 'fixture');
  sessionStorage.setItem('unrelated', 'keep');
  clearSignedOutTab();
  expect(records.map((key) => sessionStorage.getItem(key))).toEqual([null, null, null]);
  expect(sessionStorage.getItem('unrelated')).toBe('keep');
});

it('retires tab records and in-memory drafts on account replacement', () => {
  retainVerifiedTabOwner('fixture-owner');
  for (const key of records) sessionStorage.setItem(key, 'fixture');
  retainDocumentDraft('fixture-owner', 'fixture-document', draft);
  retainVerifiedTabOwner('fixture-owner');
  expect(documentDraft('fixture-owner', 'fixture-document')).toEqual(draft);
  retainVerifiedTabOwner('other-owner');
  expect(records.map((key) => sessionStorage.getItem(key))).toEqual([null, null, null]);
  expect(documentDraft('fixture-owner', 'fixture-document')).toBeUndefined();
});

it('cancels and clears report observations at either identity boundary', () => {
  const api = metricsClient();
  for (const transition of ['switch', 'sign-out']) {
    retainVerifiedTabOwner('fixture-owner');
    const entry = entryFor(api, 'fixture', 'fixture-owner');
    const cancel = vi.fn();
    entry.cancelLoad = cancel;
    entry.report = reportFixture();
    retainVerifiedTabOwner('fixture-owner');
    expect(entry.report).toBeDefined();
    expect(cancel).not.toHaveBeenCalled();
    if (transition === 'switch') retainVerifiedTabOwner('other-owner');
    else clearSignedOutTab();
    expect(cancel).toHaveBeenCalledOnce();
    expect(entry.report).toBeUndefined();
    expect(entryFor(api, 'fixture', 'fixture-owner').report).toBeUndefined();
  }
});

it('continues cleanup after a refused deletion and blocks reads until retry succeeds', () => {
  retainVerifiedTabOwner('fixture-owner');
  for (const key of records) sessionStorage.setItem(key, 'fixture');
  vi.spyOn(console, 'warn').mockImplementation(() => {});
  const remove = Storage.prototype.removeItem;
  const blocked = vi.spyOn(Storage.prototype, 'removeItem').mockImplementation(function (
    this: Storage,
    key: string,
  ) {
    if (key === records[0]) throw new Error('Storage refused deletion');
    remove.call(this, key);
  });
  clearSignedOutTab();
  expect(sessionStorage.getItem(records[1]!)).toBeNull();
  expect(sessionStorage.getItem(records[2]!)).toBeNull();
  expect(() => tabStorage()).toThrow('cleanup is pending');
  blocked.mockRestore();
  expect(tabStorage().getItem(records[0]!)).toBeNull();
});
