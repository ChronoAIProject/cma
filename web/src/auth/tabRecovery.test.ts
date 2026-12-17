import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { clearSignedOutTab, retainVerifiedTabOwner } from './tabRecovery';
import { documentDraft, retainDocumentDraft } from '../state/documents';
import { entryFor } from '../data/reportCache';
import { metricsClient, reportFixture } from '../usage/metrics/testFixtures';
import {
  agentShareHandoffPrefix,
  botSetupHandoffKey,
  documentCreationRecoveryPrefix,
  documentShareHandoffPrefix,
  sandboxCreationRecoveryPrefix,
  tabStorage,
  triggerCreateRecoveryPrefix,
} from '../state/persisted';
import { publishSignOutNotice } from '../state/authRecovery';
import { readDraftRecoverySnapshot, replaceDraftRecovery } from '../state/publicJourney';
import {
  handoffGeneration,
  stageVerifiedHandoff,
  readVerifiedHandoff,
  resetVerifiedHandoffOwner,
  suspendVerifiedHandoffOwner,
} from '../state/verifiedHandoff';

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

it.each(['this tab', 'another tab'])(
  'clears saved creation requests on sign-out in %s',
  (where) => {
    const owner = 'fixture-owner';
    retainVerifiedTabOwner(owner);
    const requests = [
      triggerCreateRecoveryPrefix + owner,
      documentCreationRecoveryPrefix + JSON.stringify([location.origin, owner]),
      sandboxCreationRecoveryPrefix + owner,
    ];
    for (const key of requests) tabStorage().setItem(key, 'fixture');
    retainVerifiedTabOwner('other-owner');
    retainVerifiedTabOwner(owner);
    expect(requests.map((key) => tabStorage().getItem(key))).toEqual([
      'fixture',
      'fixture',
      'fixture',
    ]);
    if (where === 'this tab') clearSignedOutTab();
    else {
      publishSignOutNotice();
      retainVerifiedTabOwner(owner);
    }
    expect(requests.map((key) => tabStorage().getItem(key))).toEqual([null, null, null]);
  },
);

it('keeps an unresolved Start receipt available for the original account during refresh', () => {
  retainVerifiedTabOwner('fixture-owner');
  const receipt = replaceDraftRecovery(
    'fixture-launch',
    readDraftRecoverySnapshot('fixture-launch'),
    {
      owner: 'fixture-owner',
      confirmedDigest: 'reviewed',
      command: { key: 'fixture-command', body: { trust_confirmed_digest: 'reviewed' } },
    },
  );
  retainVerifiedTabOwner('fixture-owner');
  expect(readDraftRecoverySnapshot('fixture-launch')).toEqual(receipt);
  retainVerifiedTabOwner('other-owner');
  retainVerifiedTabOwner('fixture-owner');
  expect(readDraftRecoverySnapshot('fixture-launch')).toEqual(receipt);
  clearSignedOutTab();
  expect(readDraftRecoverySnapshot('fixture-launch').recovery).toBeUndefined();
});

it('retires an unresolved Start receipt when the browser confirms sign-out elsewhere', () => {
  retainVerifiedTabOwner('fixture-owner');
  replaceDraftRecovery('fixture-launch', readDraftRecoverySnapshot('fixture-launch'), {
    owner: 'fixture-owner',
    command: { key: 'fixture-command', body: {} },
  });
  publishSignOutNotice();
  retainVerifiedTabOwner('fixture-owner');
  expect(readDraftRecoverySnapshot('fixture-launch').recovery).toBeUndefined();
});

it('reconciles a new sign-out notice after an interrupted refresh cleanup', () => {
  retainVerifiedTabOwner('fixture-owner');
  replaceDraftRecovery('fixture-launch', readDraftRecoverySnapshot('fixture-launch'), {
    owner: 'fixture-owner',
    command: { key: 'fixture-command', body: {} },
  });
  // A document replacement may leave the refresh cleanup marker behind.
  sessionStorage.setItem('cma.auth.tab-cleanup', 'refresh-owner-change');
  publishSignOutNotice();
  retainVerifiedTabOwner('fixture-owner');
  expect(readDraftRecoverySnapshot('fixture-launch').recovery).toBeUndefined();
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

it('retains a fresh pending setup after the browser sign-out notice advances', () => {
  retainVerifiedTabOwner('fixture-owner');
  sessionStorage.setItem(records[0]!, 'fixture');
  publishSignOutNotice();
  suspendVerifiedHandoffOwner();
  const setup = JSON.stringify({ v: 1, name: 'Fixture', instructions: 'Review the fixture.' });
  stageVerifiedHandoff(botSetupHandoffKey, setup, handoffGeneration());
  retainVerifiedTabOwner('fixture-owner');
  expect(sessionStorage.getItem(records[0]!)).toBeNull();
  expect(readVerifiedHandoff(botSetupHandoffKey, 'fixture-owner')).toBe(setup);
});

it('claims fresh handoffs on the next verified sign-in during notice reconciliation', () => {
  retainVerifiedTabOwner('fixture-owner');
  publishSignOutNotice();
  // Simulate the new document after leaving to authenticate.
  resetVerifiedHandoffOwner();
  const handoffs = [
    [agentShareHandoffPrefix + 'fixture', 'a'.repeat(64)],
    [documentShareHandoffPrefix + 'fixture', 'b'.repeat(64)],
    [botSetupHandoffKey, JSON.stringify({ v: 1, name: 'Fixture', instructions: 'Review.' })],
  ] as const;
  for (const [key, payload] of handoffs) stageVerifiedHandoff(key, payload, handoffGeneration());
  retainVerifiedTabOwner('next-owner');
  for (const [key, payload] of handoffs)
    expect(readVerifiedHandoff(key, 'next-owner')).toBe(payload);
});
