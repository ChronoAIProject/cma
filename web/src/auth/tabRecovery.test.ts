import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { clearSignedOutTab, retainVerifiedTabOwner, type TabCleanup } from './tabRecovery';
import { tabCleanup } from '../tabCleanup';
import { documentDraft, retainDocumentDraft } from '../state/documents';
import { entryFor } from '../data/usage/reportCache';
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

beforeEach(() => clearSignedOutTab(tabCleanup));
afterEach(() => {
  vi.restoreAllMocks();
  clearSignedOutTab(tabCleanup);
});

it('cleans application-owned tab records at confirmed sign-out', () => {
  retainVerifiedTabOwner('fixture-owner', tabCleanup);
  for (const key of records) sessionStorage.setItem(key, 'fixture');
  sessionStorage.setItem('unrelated', 'keep');
  clearSignedOutTab(tabCleanup);
  expect(records.map((key) => sessionStorage.getItem(key))).toEqual([null, null, null]);
  expect(sessionStorage.getItem('unrelated')).toBe('keep');
});

it('retires tab records and in-memory drafts on account replacement', () => {
  retainVerifiedTabOwner('fixture-owner', tabCleanup);
  for (const key of records) sessionStorage.setItem(key, 'fixture');
  retainDocumentDraft('fixture-owner', 'fixture-document', draft);
  retainVerifiedTabOwner('fixture-owner', tabCleanup);
  expect(documentDraft('fixture-owner', 'fixture-document')).toEqual(draft);
  retainVerifiedTabOwner('other-owner', tabCleanup);
  expect(records.map((key) => sessionStorage.getItem(key))).toEqual([null, null, null]);
  expect(documentDraft('fixture-owner', 'fixture-document')).toBeUndefined();
});

it('runs every feature cleanup in order at each identity boundary', () => {
  const calls: string[] = [];
  const record = (name: string) => (owner?: unknown) => {
    calls.push(typeof owner === 'string' ? `${name}: ${owner}` : name);
  };
  const recorder: TabCleanup = {
    retainAgentDraftOwner: record('Agent drafts'),
    retainTaskViewer: record('task records'),
    clearAgentFeedbackRecovery: record('feedback'),
    clearAgentTransport: record('Agent transport'),
    clearConnectionPreparations: record('connection checks'),
    clearDocumentDrafts: record('document drafts'),
    clearFatherDraftLink: record('setup link'),
    clearNewChannelDraft: record('channel draft'),
  };
  retainVerifiedTabOwner('fixture-owner', recorder);
  expect(calls.splice(0)).toEqual(['Agent drafts: fixture-owner', 'task records: fixture-owner']);
  retainVerifiedTabOwner('other-owner', recorder);
  expect(calls.splice(0)).toEqual([
    'document drafts',
    'feedback',
    'connection checks',
    'Agent transport',
    'setup link',
    'Agent drafts: other-owner',
    'setup link',
    'task records: other-owner',
  ]);
  clearSignedOutTab(recorder);
  expect(calls).toEqual([
    'setup link',
    'document drafts',
    'feedback',
    'connection checks',
    'Agent transport',
    'task records',
    'Agent drafts',
    'channel draft',
  ]);
});

it.each(['this tab', 'another tab'])(
  'clears saved creation requests on sign-out in %s',
  (where) => {
    const owner = 'fixture-owner';
    retainVerifiedTabOwner(owner, tabCleanup);
    const requests = [
      triggerCreateRecoveryPrefix + owner,
      documentCreationRecoveryPrefix + JSON.stringify([location.origin, owner]),
      sandboxCreationRecoveryPrefix + owner,
    ];
    for (const key of requests) tabStorage().setItem(key, 'fixture');
    retainVerifiedTabOwner('other-owner', tabCleanup);
    retainVerifiedTabOwner(owner, tabCleanup);
    expect(requests.map((key) => tabStorage().getItem(key))).toEqual([
      'fixture',
      'fixture',
      'fixture',
    ]);
    if (where === 'this tab') clearSignedOutTab(tabCleanup);
    else {
      publishSignOutNotice();
      retainVerifiedTabOwner(owner, tabCleanup);
    }
    expect(requests.map((key) => tabStorage().getItem(key))).toEqual([null, null, null]);
  },
);

it('keeps an unresolved Start receipt available for the original account during refresh', () => {
  retainVerifiedTabOwner('fixture-owner', tabCleanup);
  const receipt = replaceDraftRecovery(
    'fixture-launch',
    readDraftRecoverySnapshot('fixture-launch'),
    {
      owner: 'fixture-owner',
      confirmedDigest: 'reviewed',
      command: { key: 'fixture-command', body: { trust_confirmed_digest: 'reviewed' } },
    },
  );
  retainVerifiedTabOwner('fixture-owner', tabCleanup);
  expect(readDraftRecoverySnapshot('fixture-launch')).toEqual(receipt);
  retainVerifiedTabOwner('other-owner', tabCleanup);
  retainVerifiedTabOwner('fixture-owner', tabCleanup);
  expect(readDraftRecoverySnapshot('fixture-launch')).toEqual(receipt);
  clearSignedOutTab(tabCleanup);
  expect(readDraftRecoverySnapshot('fixture-launch').recovery).toBeUndefined();
});

it('retires an unresolved Start receipt when the browser confirms sign-out elsewhere', () => {
  retainVerifiedTabOwner('fixture-owner', tabCleanup);
  replaceDraftRecovery('fixture-launch', readDraftRecoverySnapshot('fixture-launch'), {
    owner: 'fixture-owner',
    command: { key: 'fixture-command', body: {} },
  });
  publishSignOutNotice();
  retainVerifiedTabOwner('fixture-owner', tabCleanup);
  expect(readDraftRecoverySnapshot('fixture-launch').recovery).toBeUndefined();
});

it('reconciles a new sign-out notice after an interrupted refresh cleanup', () => {
  retainVerifiedTabOwner('fixture-owner', tabCleanup);
  replaceDraftRecovery('fixture-launch', readDraftRecoverySnapshot('fixture-launch'), {
    owner: 'fixture-owner',
    command: { key: 'fixture-command', body: {} },
  });
  // A document replacement may leave the refresh cleanup marker behind.
  sessionStorage.setItem('cma.auth.tab-cleanup', 'refresh-owner-change');
  publishSignOutNotice();
  retainVerifiedTabOwner('fixture-owner', tabCleanup);
  expect(readDraftRecoverySnapshot('fixture-launch').recovery).toBeUndefined();
});

it('cancels and clears report observations at either identity boundary', () => {
  const api = metricsClient();
  for (const transition of ['switch', 'sign-out']) {
    retainVerifiedTabOwner('fixture-owner', tabCleanup);
    const entry = entryFor(api, 'fixture', 'fixture-owner');
    const cancel = vi.fn();
    entry.cancelLoad = cancel;
    entry.report = reportFixture();
    retainVerifiedTabOwner('fixture-owner', tabCleanup);
    expect(entry.report).toBeDefined();
    expect(cancel).not.toHaveBeenCalled();
    if (transition === 'switch') retainVerifiedTabOwner('other-owner', tabCleanup);
    else clearSignedOutTab(tabCleanup);
    expect(cancel).toHaveBeenCalledOnce();
    expect(entry.report).toBeUndefined();
    expect(entryFor(api, 'fixture', 'fixture-owner').report).toBeUndefined();
  }
});

it('continues cleanup after a refused deletion and blocks reads until retry succeeds', () => {
  retainVerifiedTabOwner('fixture-owner', tabCleanup);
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
  clearSignedOutTab(tabCleanup);
  expect(sessionStorage.getItem(records[1]!)).toBeNull();
  expect(sessionStorage.getItem(records[2]!)).toBeNull();
  expect(() => tabStorage()).toThrow('cleanup is pending');
  blocked.mockRestore();
  expect(tabStorage().getItem(records[0]!)).toBeNull();
});

it('retains a fresh pending setup after the browser sign-out notice advances', () => {
  retainVerifiedTabOwner('fixture-owner', tabCleanup);
  sessionStorage.setItem(records[0]!, 'fixture');
  publishSignOutNotice();
  suspendVerifiedHandoffOwner();
  const setup = JSON.stringify({ v: 1, name: 'Fixture', instructions: 'Review the fixture.' });
  stageVerifiedHandoff(botSetupHandoffKey, setup, handoffGeneration());
  retainVerifiedTabOwner('fixture-owner', tabCleanup);
  expect(sessionStorage.getItem(records[0]!)).toBeNull();
  expect(readVerifiedHandoff(botSetupHandoffKey, 'fixture-owner')).toBe(setup);
});

it('claims fresh handoffs on the next verified sign-in during notice reconciliation', () => {
  retainVerifiedTabOwner('fixture-owner', tabCleanup);
  publishSignOutNotice();
  // Simulate the new document after leaving to authenticate.
  resetVerifiedHandoffOwner();
  const handoffs = [
    [agentShareHandoffPrefix + 'fixture', 'a'.repeat(64)],
    [documentShareHandoffPrefix + 'fixture', 'b'.repeat(64)],
    [botSetupHandoffKey, JSON.stringify({ v: 1, name: 'Fixture', instructions: 'Review.' })],
  ] as const;
  for (const [key, payload] of handoffs) stageVerifiedHandoff(key, payload, handoffGeneration());
  retainVerifiedTabOwner('next-owner', tabCleanup);
  for (const [key, payload] of handoffs)
    expect(readVerifiedHandoff(key, 'next-owner')).toBe(payload);
});
