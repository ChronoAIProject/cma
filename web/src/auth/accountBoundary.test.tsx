import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { metricsClient, reportFixture } from '../usage/metrics/testFixtures';
import type { AuthState } from './types';

const owner = 'fixture-owner';
const { origin } = location;
const later = () => Date.now() + 60_000;
const heldTask = `cma:task-draft:v3:${JSON.stringify([origin, owner, null, 'held'])}`;
const setup = JSON.stringify({ v: 1, name: 'Fixture', instructions: 'Review the fixture.' });
const setupLink = `?setup=${encodeURIComponent(setup)}`;

/** The tab records that a verified account can leave behind, by their exact keys. */
const records: Readonly<Record<string, string | (() => string)>> = {
  // Markers written by the previous verification.
  'cma:task-viewer': owner,
  'cma:agent-draft-owner': owner,
  'cma:preparation-draft-owner': owner,
  'cma:recovery-owner-notice': 'null',
  // Agent conversation.
  [`cma:agent-draft:${JSON.stringify([origin, owner, 'agent'])}`]: 'fixture',
  'cma:agent-transport:v1:identity': JSON.stringify({ user: owner, epoch: 'fixture-epoch' }),
  'cma:agent-transport:v1:fixture-epoch:agent': 'fixture',
  [`cma:agent-access:${JSON.stringify([origin, owner, 'agent', 'request'])}`]: 'fixture',
  [`cma:message-feedback:pending:${JSON.stringify([owner, 'agent'])}`]: '{"event:1":"up"}',
  [`cma:files:pending-upload:${JSON.stringify([owner, 'agent'])}`]: 'fixture',
  [`cma:scope-update:${JSON.stringify([origin, owner, 'agent'])}`]: 'fixture',
  [`cma:stop-retry:${owner}:agent`]: 'fixture',
  [`cma-browser-control:${JSON.stringify([owner, 'agent', 1, 'context'])}`]: 'fixture',
  'cma:agent-reading-positions': JSON.stringify({ owner, positions: [] }),
  // Tasks and Sandboxes.
  [`cma:task-draft:${JSON.stringify([origin, owner, null, null])}`]: 'fixture',
  [`cma:task-draft:v3:${JSON.stringify([origin, owner, null, null])}`]: 'fixture',
  [heldTask]: 'fixture',
  [`cma:task-create-hold:${heldTask}`]: '1',
  [`cma:agent-creation:${JSON.stringify([origin, owner])}`]: 'fixture',
  [`cma:agent-recovery:${JSON.stringify([origin, owner, null, null, 'agent', 'operation'])}`]:
    'fixture',
  [`cma:resource-revocation:${JSON.stringify([owner, 'agent', 'agent'])}`]: 'fixture',
  [`cma:resource-revocation:observed:${JSON.stringify([owner, 'agent', 'agent'])}`]: 'fixture',
  [`cma:preparation-draft:v1:${JSON.stringify([origin, owner, 'launch'])}`]: 'fixture',
  [`cma:retained-recovery:${JSON.stringify([origin, owner, 'sandbox'])}`]: 'fixture',
  // Bots and channels.
  'cma:bot-father-draft:v1': 'fixture',
  'cma:bot-father-draft:v2': () =>
    JSON.stringify({ owner, expiresAt: later(), signOutNotice: null, draft: 'fixture' }),
  [`cma:bot-creation:${JSON.stringify([origin, owner])}`]: 'fixture',
  [`cma:bot-father:${JSON.stringify([origin, owner])}`]: 'fixture',
  'cma:event-gateway:new-channel:v1': JSON.stringify({ owner }),
  [`cma:channel-draft:user:${owner}`]: 'fixture',
  [`cma:channel-outbound:${JSON.stringify([origin, owner, 'channel'])}`]: 'fixture',
  [`cma.eg.partition-reset:v1:${JSON.stringify([owner, 'record', 'channel'])}`]: 'fixture',
  // Connections.
  'cma.connection-same-tab.v1': 'fixture',
  'cma.connection-recovery.v1.fixture': 'fixture',
  'cma.connection.fixture': 'fixture',
  [`cma:connection-intent-66:user:${owner}`]: 'fixture',
  // Sharing handoffs.
  'cma:agent-share:fixture': () =>
    JSON.stringify({
      owner,
      expiresAt: later(),
      signOutNotice: null,
      agentToken: 'a'.repeat(64),
    }),
  'cma:document-share:fixture': () =>
    JSON.stringify({ owner, expiresAt: later(), signOutNotice: null, token: 'b'.repeat(64) }),
  // Requests whose outcome can still be uncertain.
  'cma:public-intent': 'fixture',
  'cma:draft-credential-recovery:fixture': 'fixture',
  [`cma:trigger-create:user:${owner}`]: 'fixture',
  [`cma:document-creation:${JSON.stringify([origin, owner])}`]: 'fixture',
  [`cma:sandbox-creation:user:${owner}`]: 'fixture',
  // Navigation and notices.
  [`cma:navigation-filters:v1:${JSON.stringify([origin, owner, ''])}`]: 'fixture',
  'cma:usage-sign-in-selection': 'fixture',
  'cma.history-document.fixture': 'fixture',
  [`cma:deletion-notice:v1:${owner}`]: '["stored"]',
  'cma:legal-consent-recovery': 'fixture',
  // Outside the account boundary.
  'cma.auth.silent-attempt': '1',
  unrelated: 'fixture',
};

const account = (id: string): AuthState => ({
  status: 'authenticated',
  user: { id, handle: 'Fixture', capabilities: [], visitor: false },
});
const outage: AuthState = {
  status: 'error',
  reason: 'identity_unavailable',
  message: 'The identity service is temporarily unavailable.',
};

/** Load the application modules as a new document would, with nothing held in memory. */
async function openTab(initial: AuthState) {
  vi.resetModules();
  const [
    { AuthContextProvider, useAuth },
    { tabCleanup },
    documents,
    recovery,
    notices,
    reports,
    connections,
  ] = await Promise.all([
    import('./context'),
    import('../tabCleanup'),
    import('../state/documents'),
    import('../state/agentRecovery'),
    import('../state/deletionNotice'),
    import('../data/usage/reportCache'),
    import('../connections/preparation'),
  ]);
  const current = vi.fn<() => Promise<AuthState>>().mockResolvedValue(initial);
  const signOut = vi.fn<() => Promise<void>>().mockResolvedValue(undefined);
  function View() {
    const { state, signIn, signOut } = useAuth();
    return (
      <>
        <p>{state.status === 'authenticated' ? state.user.id : state.status}</p>
        <button onClick={() => void signIn()}>Sign in</button>
        <button onClick={() => void signOut()}>Sign out</button>
      </>
    );
  }
  const view = render(
    <AuthContextProvider
      tabCleanup={tabCleanup}
      provider={{ current, signIn: async () => {}, signOut }}
    >
      <View />
    </AuthContextProvider>,
  );
  await act(async () => {});
  const click = (name: string) =>
    act(async () => {
      fireEvent.click(screen.getByRole('button', { name }));
    });
  return {
    signOut,
    click,
    close: () => view.unmount(),
    async verify(next: AuthState) {
      current.mockResolvedValue(next);
      await act(async () => {
        fireEvent.focus(window);
      });
    },
    async signIn(next: AuthState) {
      current.mockResolvedValue(next);
      await click('Sign in');
    },
    retainInMemory() {
      const draft = { title: 'Fixture', markdown: 'Fixture text', sourceRevision: 1 };
      documents.retainDocumentDraft(owner, 'document', draft);
      recovery.feedbackAuthority(owner, true);
      recovery.retainReasonDraft('agent', owner, 'event:1', { reasons: [], comment: 'Fixture' });
      const report = reports.entryFor(metricsClient(), 'fixture', owner);
      report.report = reportFixture();
      const refuse = () =>
        vi.spyOn(Storage.prototype, 'setItem').mockImplementationOnce(() => {
          throw new Error('Storage refused the record');
        });
      // Both fall back to memory when the tab refuses to store them.
      refuse();
      recovery.retainFeedback('second-agent', owner, 'event:1', 'up');
      refuse();
      notices.retainDismissedDeletionNotices('memory-owner', ['fixture']);
      const connection = connections.createPreparedConnectionHandoff({
        report: { ready: true } as Parameters<
          typeof connections.createPreparedConnectionHandoff
        >[0]['report'],
        observedAt: performance.now(),
        prepared: true,
      });
      const held: readonly (readonly [string, () => unknown])[] = [
        ['document draft', () => documents.documentDraft(owner, 'document')],
        ['feedback comment', () => recovery.reasonDraft('agent', owner, 'event:1')],
        ['feedback vote', () => recovery.pendingFeedback('second-agent', owner)['event:1']],
        ['deletion notice', () => notices.readDismissedDeletionNotices('memory-owner')[0]],
        ['usage report', () => report.report],
        ['connection check', connection],
      ];
      return () => held.filter(([, read]) => read() !== undefined).map(([name]) => name);
    },
  };
}
type Tab = Awaited<ReturnType<typeof openTab>>;

const anonymous: AuthState = { status: 'anonymous' };
const memory = [
  'document draft',
  'feedback comment',
  'feedback vote',
  'deletion notice',
  'usage report',
  'connection check',
];
const all = Object.keys(records);
const outsideAccount = ['cma.auth.silent-attempt', 'unrelated'];
// These requests are bound to their owner and wait for the original account to return.
const uncertainRequests = [
  heldTask,
  `cma:task-create-hold:${heldTask}`,
  'cma:public-intent',
  'cma:draft-credential-recovery:fixture',
  `cma:trigger-create:user:${owner}`,
  `cma:document-creation:${JSON.stringify([origin, owner])}`,
  `cma:sandbox-creation:user:${owner}`,
];
const markers = {
  'cma:task-viewer': 'next-owner',
  'cma:agent-draft-owner': 'next-owner',
  'cma:preparation-draft-owner': 'next-owner',
};
const preparationDraft = `cma:preparation-draft:v1:${JSON.stringify([origin, owner, 'launch'])}`;

interface Path {
  /** Returns the tab that replaced the original, when the page was loaded again. */
  readonly run: (tab: Tab) => Promise<Tab | void>;
  readonly kept: readonly string[];
  readonly changed?: Readonly<Record<string, unknown>>;
  readonly memory?: readonly string[];
  readonly setupLink?: true;
}

const signedOut = { kept: outsideAccount, memory: [] };
const nextAccount = {
  kept: [...outsideAccount, ...uncertainRequests, 'cma:recovery-owner-notice'],
  changed: markers,
  memory: [],
};
const sameAccount = { kept: all, memory, setupLink: true } as const;
const without = (...keys: string[]) => all.filter((key) => !keys.includes(key));
const reload = (tab: Tab, next: AuthState) => {
  tab.close();
  return openTab(next);
};
const signOutNotice = crypto.randomUUID();
const publishSignOut = () => localStorage.setItem('cma.auth.sign-out', signOutNotice);

const paths: Readonly<Record<string, Path>> = {
  'sign-out': { run: (tab) => tab.click('Sign out'), ...signedOut },
  'sign-out in another tab': {
    run: () =>
      act(async () => {
        publishSignOut();
        fireEvent(window, new StorageEvent('storage', { key: 'cma.auth.sign-out' }));
      }),
    ...signedOut,
  },
  'sign-out confirmed on the standalone page': {
    run: (tab) => {
      sessionStorage.setItem('cma.auth.confirmed-sign-out', '1');
      return reload(tab, anonymous);
    },
    ...signedOut,
  },
  'same account after a sign-out this tab did not see': {
    run: (tab) => {
      publishSignOut();
      return reload(tab, account(owner));
    },
    kept: [
      ...outsideAccount,
      heldTask,
      `cma:task-create-hold:${heldTask}`,
      'cma:public-intent',
      'cma:task-viewer',
      'cma:agent-draft-owner',
      'cma:preparation-draft-owner',
    ],
    changed: { 'cma:recovery-owner-notice': JSON.stringify(signOutNotice) },
    setupLink: true,
  },
  'account change': { run: (tab) => tab.verify(account('next-owner')), ...nextAccount },
  'account change at sign-in': {
    run: async (tab) => {
      await tab.verify(anonymous);
      await tab.signIn(account('next-owner'));
    },
    ...nextAccount,
  },
  'account change after a reload': {
    run: (tab) => reload(tab, account('next-owner')),
    ...nextAccount,
  },
  'same account': { run: (tab) => tab.verify(account(owner)), ...sameAccount },
  'same account at sign-in': {
    run: async (tab) => {
      await tab.verify(anonymous);
      await tab.signIn(account(owner));
    },
    ...sameAccount,
    // A lapse removes preparation drafts, and signing in saves the setup link again.
    kept: without('cma:bot-father-draft:v1', 'cma:bot-father-draft:v2', preparationDraft),
    changed: { 'cma:bot-father-draft:v2': expect.stringContaining('Review the fixture.') },
  },
  'same account after a reload': {
    run: (tab) => reload(tab, account(owner)),
    ...sameAccount,
    kept: without('cma:bot-father-draft:v1'),
  },
  'unavailable identity check': { run: (tab) => tab.verify(outage), ...sameAccount },
  'lapsed session': {
    run: (tab) => tab.verify(anonymous),
    ...sameAccount,
    kept: without('cma:preparation-draft-owner', preparationDraft),
    changed: { 'cma:preparation-draft-owner': '' },
  },
  'unconfirmed sign-out': {
    run: (tab) => {
      tab.signOut.mockRejectedValue(new Error('Sign-out did not complete.'));
      return tab.click('Sign out');
    },
    ...sameAccount,
  },
};

beforeEach(() => {
  vi.spyOn(console, 'warn').mockImplementation(() => {});
  history.replaceState({}, '', `/bots/new${setupLink}`);
});
afterEach(() => {
  vi.restoreAllMocks();
  history.replaceState({}, '', '/');
});

it.each(Object.entries(paths))('limits the records a tab retains: %s', async (_name, path) => {
  const original = await openTab(account(owner));
  for (const [key, value] of Object.entries(records))
    sessionStorage.setItem(key, typeof value === 'function' ? value() : value);
  const seeded = { ...sessionStorage };
  expect(Object.keys(seeded).sort()).toEqual([...all].sort());
  const readMemory = original.retainInMemory();

  const reloaded = await path.run(original);

  const remaining = Object.entries({ ...sessionStorage });
  const kept = remaining.filter(([key, value]) => seeded[key] === value).map(([key]) => key);
  const changed = remaining.filter(([key, value]) => seeded[key] !== value);
  expect(kept.sort()).toEqual([...path.kept].sort());
  expect(Object.fromEntries(changed)).toEqual(path.changed ?? {});
  // A new document starts with nothing in memory.
  if (!reloaded) expect(readMemory()).toEqual(path.memory);
  expect(location.search).toBe(path.setupLink ? setupLink : '');
});
