import { act, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { AuthContextProvider } from '../auth/context';
import { tabCleanup } from '../tabCleanup';
import { useAuthenticatedSubject } from '../auth/identity';
import { createNyxidAuthProvider } from '../auth/nyxid';
import type { AgentTranscript } from '../api/types';
import { conversationFromTranscript, foldAgentEvent, foldLiveEvent } from './conversation';
import { failureMessage } from './failureMessage';
import { MessageStream } from './MessageStream';
import { StreamEntry } from './StreamEntry';
import { mergeTranscriptSnapshot } from './chronology';

const fallback =
  'The Agent run failed. Its delivery or task effects may be incomplete. Review the conversation before sending another message.';
const sentinel = 'PRIVATE_UPSTREAM_SENTINEL';
const diagnostics = `${sentinel} http://127.0.0.1:9876/private Ray ID: synthetic-ray X-Proxy: synthetic-header`;
const html = (status: number) =>
  `unexpected status ${status}: <!doctype html><html><style>.proxy{color:red}</style><body>${diagnostics}</body></html>`;
const bodies: readonly [string, unknown][] = [
  ['untyped 402', 'unexpected status 402 Payment Required'],
  ['503 HTML', html(503)],
  ['524 HTML', html(524)],
  ['JSON', JSON.stringify({ error: diagnostics, status: 503 })],
  ['plain text', diagnostics],
  ['empty', ''],
  ['missing', undefined],
  ['malformed text', `{ "error": "${diagnostics}`],
  ['malformed value', { message: diagnostics, status: 524 }],
  ['overlong', diagnostics.repeat(4096)],
];
const categories = [
  'provider_failure',
  'provider_turn_failed',
  `unknown-${sentinel}`,
  undefined,
  { class: 'upstream_unavailable', status: 503 },
  'upstream_unavailable',
  'upstream_timeout',
  'insufficient_credits',
  'permission_denied',
  'agent_log_capacity_exceeded',
];
const at = '2026-11-18T00:00:00Z';
const creditsUrl = 'https://identity.example.test/billing';
const suppliedByFailure = 'https://foreign.example.test/billing';
const transcript: AgentTranscript = {
  agentId: 'local-agent',
  throughSeq: 4,
  turns: [
    {
      turnSequence: 1,
      startedAt: at,
      ownerMessage: 'Earlier question',
      agentMessages: ['Earlier answer'],
      messages: [
        { sequence: 2, role: 'user', content: 'Earlier question', appendedAt: at },
        { sequence: 3, role: 'assistant', content: 'Earlier answer', appendedAt: at },
      ],
      outcome: { type: 'completed', at },
    },
  ],
};
const currentTurn = {
  turnSequence: 5,
  startedAt: at,
  ownerMessage: 'Current question',
  agentMessages: ['Partial answer'],
  messages: [
    { sequence: 6, role: 'user' as const, content: 'Current question', appendedAt: at },
    { sequence: 7, role: 'assistant' as const, content: 'Partial answer', appendedAt: at },
  ],
  retainedOutput: { available: true },
};

function failed(path: 'live' | 'durable' | 'transcript', category: unknown, detail: unknown) {
  const failure = { class: category, detail, url: suppliedByFailure };
  if (path === 'transcript')
    return conversationFromTranscript({
      ...transcript,
      throughSeq: 8,
      turns: [...transcript.turns, { ...currentTurn, outcome: { type: 'failed', failure, at } }],
    });
  const active = conversationFromTranscript({
    ...transcript,
    throughSeq: 7,
    turns: [...transcript.turns, { ...currentTurn, outcome: { type: 'active' } }],
  });
  return path === 'live'
    ? foldLiveEvent(
        active,
        {
          type: 'RUN_ERROR',
          threadId: 'local-agent',
          runId: '5',
          timestamp: at,
          code: category,
          message: detail,
          url: suppliedByFailure,
          'cma:retainedOutput': { available: true },
        },
        'local-agent',
      )
    : foldAgentEvent(active, {
        seq: 8,
        appendedAt: at,
        retainedOutput: { available: true },
        kind: { type: 'turn_failed', turn_sequence: 5, failure },
      });
}

afterEach(() => vi.unstubAllGlobals());

function SignedInSubject() {
  return <span>{useAuthenticatedSubject()}</span>;
}

async function renderCreditsRecovery(
  conversation: ReturnType<typeof failed>,
  configuredUrl: string | undefined,
) {
  vi.stubGlobal(
    'fetch',
    vi.fn(async () =>
      Response.json({
        authenticated: true,
        subject: 'signed-in-fixture',
        model_credits_management_url: configuredUrl,
      }),
    ),
  );
  render(
    <AuthContextProvider tabCleanup={tabCleanup} provider={createNyxidAuthProvider()}>
      <SignedInSubject />
      <MessageStream conversation={conversation} onApproval={vi.fn()} />
    </AuthContextProvider>,
  );
  await screen.findByText('signed-in-fixture');
}

it.each([
  ['provider_turn_failed', 'The model service reported an error', 'Model service error', 503],
  ['upstream_timeout', 'Service request timed out', 'Upstream request timed out', 504],
  ['upstream_unavailable', 'Service temporarily unavailable', 'Upstream service unavailable', 502],
  ['insufficient_credits', 'Out of model credits', 'Insufficient model credits', 402],
] as const)(
  'opens category-only details from the keyboard for %s',
  async (category, heading, label, providerStatus) => {
    const user = userEvent.setup();
    const conversation = failed('live', category, html(providerStatus));
    render(<MessageStream conversation={conversation} onApproval={vi.fn()} />);

    const card = screen.getByRole('article', { name: heading });
    expect(within(card).getByRole('heading', { name: heading })).toBeVisible();
    const details = within(card).getByRole('button', { name: 'Details' });
    expect(details).toHaveAttribute('aria-expanded', 'false');
    act(() => details.focus());
    await user.keyboard('[Enter]');
    expect(details).toHaveAttribute('aria-expanded', 'true');
    expect(within(card).getByText(label, { exact: true })).toBeVisible();
    expect(within(card).queryByText('HTTP status', { exact: true })).toBeNull();
    expect(within(card).queryByText(String(providerStatus), { exact: true })).toBeNull();
    await user.keyboard('[Space]');
    expect(details).toHaveAttribute('aria-expanded', 'false');
  },
);

describe.each(['live', 'durable', 'transcript'] as const)('%s failed turns', (path) => {
  it.each(bodies)('omits the entire %s body for every failure category', (_name, detail) => {
    const fetcher = vi.fn();
    const onApproval = vi.fn();
    vi.stubGlobal('fetch', fetcher);
    for (const category of categories) {
      const state = failed(path, category, detail);
      const notice = state.recovery[0]!;
      const view = render(
        <StreamEntry
          entry={{ kind: 'recovery', item: notice }}
          approvalBusy={false}
          onApproval={onApproval}
        />,
      );
      const projected = failureMessage(category);
      const details = screen.queryByRole('button', { name: 'Details' });
      if (projected.technicalDetails) {
        const card = screen.getByRole('article');
        expect(within(card).getByRole('heading')).toBeVisible();
        expect(within(card).getByText(projected.detail)).toBeVisible();
        expect(details).toHaveAttribute('aria-expanded', 'false');
        expect(within(card).queryByText(/automatically replay/)).toBeNull();
      } else {
        expect(screen.getByText('Agent run failed')).toBeVisible();
        expect(screen.getByText(fallback)).toBeVisible();
        expect(screen.getByRole('status')).toHaveTextContent('does not automatically replay');
        expect(screen.getByRole('status')).toHaveTextContent('may repeat effects');
        expect(details).toBeNull();
      }
      expect(notice.code).toBeUndefined();
      expect(JSON.stringify(notice)).not.toContain(sentinel);
      for (const privateText of [
        sentinel,
        '127.0.0.1',
        'synthetic-ray',
        'X-Proxy',
        '.proxy',
        'doctype',
        'provider_failure',
      ])
        expect(document.body.innerHTML).not.toContain(privateText);
      expect(screen.queryByRole('link')).not.toBeInTheDocument();
      expect(screen.queryByRole('button', { name: /retry/i })).not.toBeInTheDocument();
      expect(fetcher).not.toHaveBeenCalled();
      expect(onApproval).not.toHaveBeenCalled();
      view.unmount();
    }
  });

  it.each([
    ['insufficient_credits', true],
    ['owner_budget_exhausted', false],
    ['provider_failure', false],
  ] as const)(
    'links to the account management page only for the typed credit refusal (%s)',
    async (category, show) => {
      const state = failed(path, category, 'unexpected status 402 Payment Required');
      await renderCreditsRecovery(state, creditsUrl);
      const link = screen.queryByRole('link', {
        name: 'Check credits in NyxID (opens in a new tab)',
      });
      if (show) {
        expect(link).toHaveAttribute('href', creditsUrl);
        expect(link).toHaveAttribute('target', '_blank');
        expect(link).toHaveAttribute('rel', 'noreferrer noopener');
      } else {
        expect(link).not.toBeInTheDocument();
      }
    },
  );

  it('retains terminal state, identity, output and chronology through replay', () => {
    const state = failed(path, 'provider_failure', html(503));
    expect(state.activeRunId).toBeUndefined();
    expect(state.turnOutcomes).toEqual({ '1': 'completed', '5': 'failed' });
    expect(state.cursor).toBe(path === 'live' ? 7 : 8);
    expect(state.turnTiming?.['5']).toEqual({ startedAt: at, finishedAt: at });
    expect(state.recovery[0]).toMatchObject({ runId: '5', retainedOutput: { available: true } });
    expect(state.messages.map(({ id, runId, content }) => ({ id, runId, content }))).toEqual([
      { id: 'event:2', runId: '1', content: 'Earlier question' },
      { id: 'event:3', runId: '1', content: 'Earlier answer' },
      { id: 'event:6', runId: '5', content: 'Current question' },
      { id: 'event:7', runId: '5', content: 'Partial answer' },
    ]);
    const ordered = (snapshot: typeof state) =>
      mergeTranscriptSnapshot(
        conversationFromTranscript({ agentId: transcript.agentId, throughSeq: 0, turns: [] }),
        snapshot,
      );
    const view = render(<MessageStream conversation={ordered(state)} onApproval={vi.fn()} />);
    const text = document.body.textContent!;
    expect(text.indexOf('Earlier answer')).toBeLessThan(text.indexOf('Current question'));
    expect(text.indexOf('Partial answer')).toBeLessThan(text.indexOf('Agent run failed'));
    view.rerender(
      <MessageStream
        conversation={ordered(failed('transcript', 'provider_failure', html(503)))}
        onApproval={vi.fn()}
      />,
    );
    expect(screen.getByText(fallback)).toBeVisible();
    expect(document.body.innerHTML).not.toContain(sentinel);
  });
});

it.each([
  undefined,
  'http://identity.example.test/billing',
  'javascript:alert(1)',
  'https://user@identity.example.test/billing',
  'https://identity.example.test/billing?next=somewhere',
  'https://identity.example.test/billing#credits',
  'https://identity.example.test/redirect',
])('omits an absent or unsafe credits URL (%s)', async (configuredUrl) => {
  const state = failed('live', 'insufficient_credits', creditsUrl);
  await renderCreditsRecovery(state, configuredUrl);
  expect(screen.getByRole('heading', { name: 'Out of model credits' })).toBeVisible();
  expect(screen.queryByRole('link', { name: /check credits in NyxID/i })).not.toBeInTheDocument();
});

const cards = [
  [
    'provider_turn_failed',
    'The model service reported an error',
    'The cause is unknown. Review saved work before sending another message.',
  ],
  [
    'upstream_unavailable',
    'Service temporarily unavailable',
    'Check what finished in the conversation before sending another message.',
  ],
  [
    'upstream_timeout',
    'Service request timed out',
    'Check what finished in the conversation before sending another message.',
  ],
  [
    'insufficient_credits',
    'Out of model credits',
    'Add credits in NyxID, then send a message to continue.',
  ],
  [
    'owner_budget_exhausted',
    'Daily model budget used',
    'Send a message when the account’s daily model budget is available again.',
  ],
  [
    'turn_budget_exhausted',
    'Turn budget reached',
    'Send a smaller request when model budget is available.',
  ],
  [
    'platform_budget_exhausted',
    'CMA model budget reached',
    'Send a message when CMA can accept new work again.',
  ],
  ['budget_unavailable', 'Can’t check model budget', 'Wait a moment, then send a new message.'],
  [
    'permission_denied',
    'Permission denied',
    'Check the required access with the Sandbox owner before sending another message.',
  ],
  [
    'agent_log_capacity_exceeded',
    'Conversation storage limit reached',
    'Review any saved results here before starting a new task.',
  ],
] as const;

it.each(cards)('renders the approved %s card', (category, heading, detail) => {
  render(
    <MessageStream conversation={failed('transcript', category, html(503))} onApproval={vi.fn()} />,
  );
  const card = screen.getByRole('article', { name: heading });
  expect(within(card).getByRole('heading', { name: heading })).toBeVisible();
  expect(within(card).getByText(detail)).toBeVisible();
  expect(within(card).getByRole('button', { name: 'Details' })).toHaveAttribute(
    'aria-expanded',
    'false',
  );
  expect(failureMessage(category).technicalDetails).toEqual({
    category,
  });
});

it.each([
  null,
  undefined,
  '',
  503,
  524,
  [],
  {},
  '503',
  '524',
  'toString',
  '__proto__',
  'UPSTREAM_TIMEOUT',
  'upstream_timeout ',
  sentinel.repeat(10000),
])('uses a bounded generic message for unrecognized class %#', (category) => {
  const message = failureMessage(category);
  expect(message.detail).toBe(fallback);
  expect(message.technicalDetails).toBeUndefined();
  expect(JSON.stringify(message).length).toBeLessThan(600);
});

it('keeps sign-in recovery separate from failed-turn details', () => {
  const state = foldAgentEvent(conversationFromTranscript(transcript), {
    seq: 5,
    appendedAt: at,
    kind: {
      type: 'sign_in_required',
      message: 'Sign in to continue.',
      url: 'https://example.test/sign-in',
      code: 'SYNTHETIC-CODE',
    },
  });
  render(<MessageStream conversation={state} onApproval={vi.fn()} />);
  expect(screen.getByRole('link', { name: 'Continue sign in' })).toHaveAttribute(
    'href',
    'https://example.test/sign-in',
  );
  expect(screen.getByText('SYNTHETIC-CODE')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Details' })).not.toBeInTheDocument();
  expect(state.turnOutcomes).toEqual({ '1': 'completed' });
});
