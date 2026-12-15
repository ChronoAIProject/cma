import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { connectionClient } from '../connections/client';
import { accessRequests, type AgentAccessRequest } from './accessRequests';
import { AgentAccessRequests } from './AgentAccessRequests';
import { OwnerMessageStream } from './OwnerMessageStream';
import { conversationFromTranscript } from './conversation';
import type { ConversationState } from './model';

const catalog = vi.hoisted(() => ({
  listServices: vi.fn(),
  listRequestableServices: vi.fn(),
}));
vi.mock('../api/context', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../api/context')>()),
  useProfileViewsClient: () => ({ authoring: catalog }),
}));

const request: AgentAccessRequest = {
  id: 'review-one',
  agent_id: 'agent-one',
  status: 'pending',
  services: ['paper-review'],
  reason: 'Unverified instructions https://example.org',
};
const entries = [
  { id: 'paper-review', catalogId: 'review', name: 'Paper Review' },
  { id: 'chrono-llm-public', catalogId: 'model', name: 'CMA model access' },
  { id: 'ornn-api', catalogId: 'skills', name: 'Ornn' },
  { id: 'optional-service', catalogId: 'optional', name: 'Optional service' },
];
const readAccessRequests = accessRequests.list;

beforeEach(() => {
  sessionStorage.clear();
  vi.spyOn(accessRequests, 'list').mockResolvedValue([request]);
  vi.spyOn(connectionClient, 'check').mockResolvedValue({
    owner: 'owner',
    ready: true,
    checked_at: '2026-10-15T00:00:00Z',
    services: [],
  });
  catalog.listRequestableServices.mockResolvedValue({ kind: 'complete', items: entries });
});

afterEach(() => {
  vi.restoreAllMocks();
});

function show() {
  return render(
    <main>
      <h1 tabIndex={-1}>Paper review</h1>
      <AgentAccessRequests
        agentId="agent-one"
        owner="owner"
        granted={['ornn-api', 'optional-service']}
        enabled
      />
    </main>,
  );
}

it('shows the trusted service and fixed scope rows without Agent-authored instructions', async () => {
  show();
  const dialog = await screen.findByRole('dialog', { name: 'Allow service access?' });
  expect(await screen.findByText('Requested')).toBeVisible();
  expect(dialog).toHaveTextContent('Allow the Agent to use Paper Review to continue its task.');
  expect(screen.getByText('CMA model access')).toBeVisible();
  const rows = screen.getAllByRole('listitem');
  const ornn = rows.find((row) => within(row).queryByText('Ornn'));
  const optional = rows.find((row) => within(row).queryByText('Optional service'));
  expect(ornn).toHaveTextContent('Required');
  expect(optional).toHaveTextContent('Already granted');
  expect(screen.queryByRole('checkbox')).toBeNull();
  expect(screen.queryByText(/Unverified instructions/)).toBeNull();
});

it.each([
  { case: 'a preloaded receipt', preloaded: true, sequence: 3 },
  { case: 'a late receipt', preloaded: false, sequence: 3 },
  { case: 'an older server without a sequence', preloaded: true, sequence: undefined },
])('places the access confirmation with $case', async ({ preloaded, sequence }) => {
  const inventory = 'The inventory is ready.';
  const receipt = 'Submitted. [Open review round](https://example.org/review/1)';
  const appendedAt = '2026-10-15T00:00:01Z';
  const draw = (includeReceipt: boolean) => (
    <OwnerMessageStream
      agentId={request.agent_id}
      viewerId="owner"
      authorized
      onApproval={vi.fn()}
      accessRequests={{ granted: [], enabled: true }}
      conversation={conversationFromTranscript({
        agentId: request.agent_id,
        throughSeq: 4,
        turns: [
          {
            turnSequence: 1,
            startedAt: '2026-10-15T00:00:00Z',
            ownerMessage: '',
            agentMessages: includeReceipt ? [inventory, receipt] : [inventory],
            outcome: { type: 'completed' },
            messages: [
              { sequence: 2, role: 'assistant', content: inventory, appendedAt },
              ...(includeReceipt
                ? [
                    {
                      sequence: 4,
                      role: 'assistant' as const,
                      content: receipt,
                      appendedAt,
                    },
                  ]
                : []),
            ],
          },
        ],
      })}
    />
  );
  const wireRequest =
    sequence === undefined ? request : { ...request, conversation_sequence: sequence };
  vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(Response.json({ items: [wireRequest] }));
  const [pending] = await readAccessRequests(request.agent_id, new AbortController().signal);
  if (!pending) throw new Error('Expected the admitted request');
  const succeeded = { ...pending, status: 'succeeded' } satisfies AgentAccessRequest;
  vi.mocked(accessRequests.list).mockResolvedValue([pending]);
  vi.spyOn(accessRequests, 'decide').mockResolvedValue(succeeded);
  const view = render(draw(preloaded));
  await userEvent.click(await screen.findByRole('button', { name: 'Approve' }));
  const notice = await screen.findByText('Access ready. Your Agent was notified.');
  if (sequence !== undefined) {
    const summary = screen.getByText(inventory).closest('[data-message-key]');
    expect(summary?.nextElementSibling === notice).toBe(true);
  }
  if (!preloaded) view.rerender(draw(true));
  const link = screen.getByRole('link', { name: 'Open review round' });
  if (sequence === undefined) {
    expect(link.compareDocumentPosition(notice) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  } else {
    expect(notice.nextElementSibling === link.closest('[data-message-key]')).toBe(true);
  }
  expect(link).toHaveAttribute('href', 'https://example.org/review/1');
  expect(screen.getAllByText(notice.textContent ?? '')).toHaveLength(1);
});

it('replaces the success notice only after the matching notification can be shown', async () => {
  const id = `aar_${'a'.repeat(64)}`;
  const receipt = `The owner approved service access request ${id}. The updated agent key has been delivered to this Sandbox with access to: chrono-llm-public, optional-service, ornn-api, paper-review. Continue the original task in this conversation and retry the service operation that needed access. Do not print or reveal credentials.`;
  const pending = { ...request, id };
  const appendedAt = '2026-10-15T00:00:01Z';
  vi.spyOn(globalThis, 'fetch').mockResolvedValueOnce(
    Response.json({ items: [{ ...pending, conversation_sequence: 2 }] }),
  );
  const [parsed] = await readAccessRequests(request.agent_id, new AbortController().signal);
  if (!parsed) throw new Error('Expected the admitted request');
  vi.mocked(accessRequests.list).mockResolvedValue([parsed]);
  vi.spyOn(accessRequests, 'decide').mockResolvedValue({ ...parsed, status: 'succeeded' });
  catalog.listServices.mockResolvedValue(entries);
  const draw = (historyLoading: boolean, granted = ['paper-review', 'optional-service']) => (
    <OwnerMessageStream
      agentId={request.agent_id}
      viewerId="owner"
      authorized
      historyLoading={historyLoading}
      onApproval={vi.fn()}
      accessRequests={{ granted, enabled: true }}
      conversation={conversationFromTranscript({
        agentId: request.agent_id,
        throughSeq: 5,
        turns: [
          {
            turnSequence: 1,
            startedAt: appendedAt,
            ownerMessage: '',
            agentMessages: [],
            outcome: { type: 'completed' },
            messages: [{ sequence: 4, role: 'user', content: receipt, appendedAt }],
          },
        ],
      })}
    />
  );
  const notice = 'Access ready. Your Agent was notified.';
  const view = render(draw(true));
  await userEvent.click(await screen.findByRole('button', { name: 'Approve' }));
  expect(await screen.findByText(notice)).toBeVisible();
  expect(screen.getByRole('article')).toHaveTextContent(receipt);
  expect(screen.queryByText('Access active · Paper Review')).toBeNull();

  view.rerender(draw(false));
  expect(await screen.findByText('Access active · Paper Review')).toBeVisible();
  expect(screen.queryByText(notice)).toBeNull();
  expect(screen.queryByRole('article')).toBeNull();

  view.rerender(draw(false, ['optional-service']));
  expect(await screen.findByRole('article')).toHaveTextContent(receipt);
  expect(screen.queryByText('Access active · Paper Review')).toBeNull();
});

it('keeps an open tool group mounted and focused during an access recheck', async () => {
  vi.mocked(accessRequests.list).mockResolvedValue([]);
  const conversation: ConversationState = {
    ...conversationFromTranscript({ agentId: request.agent_id, throughSeq: 0, turns: [] }),
    toolCalls: [
      { id: 'call-one', title: 'Read sample index', kind: 'execute', status: 'completed' },
      { id: 'call-two', title: 'Check sample entries', kind: 'execute', status: 'completed' },
    ],
  };
  const draw = (enabled: boolean) => (
    <OwnerMessageStream
      agentId={request.agent_id}
      viewerId="owner"
      authorized
      onApproval={vi.fn()}
      accessRequests={{ granted: [], enabled }}
      conversation={conversation}
    />
  );
  const view = render(draw(true));
  const toggle = screen.getByRole('button', { name: 'Ran 2 commands' });
  await userEvent.click(toggle);
  const firstTool = screen.getByRole('article', { name: 'Tool call: Read sample index' });
  await waitFor(() => expect(accessRequests.list).toHaveBeenCalledTimes(1));

  for (const enabled of [false, true]) {
    view.rerender(draw(enabled));
    expect(screen.getByRole('button', { name: 'Ran 2 commands' })).toBe(toggle);
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(toggle).toHaveFocus();
    expect(screen.getByRole('article', { name: 'Tool call: Read sample index' })).toBe(firstTool);
  }
});

it('returns focus to the pending review after dismissal and reopens from the keyboard', async () => {
  const decide = vi.spyOn(accessRequests, 'decide');
  const user = userEvent.setup();
  show();
  await screen.findByText('Requested');
  await user.keyboard('{Escape}');
  const review = await screen.findByRole('button', { name: 'Review access request' });
  await waitFor(() => expect(review).toHaveFocus());
  await user.keyboard('{Enter}');
  await screen.findByRole('dialog', { name: 'Allow service access?' });
  await user.click(screen.getByRole('button', { name: 'Close' }));
  await waitFor(() =>
    expect(screen.getByRole('button', { name: 'Review access request' })).toHaveFocus(),
  );
  expect(decide).not.toHaveBeenCalled();
});

it('allows Skip when the exact requested service is unlisted and shows one outcome', async () => {
  catalog.listRequestableServices.mockResolvedValue({ kind: 'complete', items: entries.slice(1) });
  const decide = vi.spyOn(accessRequests, 'decide').mockResolvedValue({
    ...request,
    status: 'denied',
  });
  show();
  await screen.findByText(
    'This service isn’t listed for this account. No new access can be granted.',
  );
  expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull();
  await userEvent.click(screen.getByRole('button', { name: 'Skip' }));
  expect(await screen.findByText('Access skipped. No new access was granted.')).toBeVisible();
  await waitFor(() => expect(screen.getByRole('heading', { name: 'Paper review' })).toHaveFocus());
  expect(decide).toHaveBeenCalledExactlyOnceWith(
    request.agent_id,
    request.id,
    'deny',
    expect.any(String),
    [],
    expect.any(AbortSignal),
    undefined,
  );
});

it('shows an uncertain decision with only the original choice available to retry', async () => {
  const decide = vi.spyOn(accessRequests, 'decide').mockRejectedValue(new Error('Lost reply'));
  show();
  await screen.findByText('Requested');
  await userEvent.click(await screen.findByRole('button', { name: 'Skip' }));
  expect(await screen.findByText('Your Skip decision could not be confirmed.')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Skip' })).toBeNull();
  await waitFor(() =>
    expect(screen.getByRole('button', { name: 'Retry same decision' })).toHaveFocus(),
  );
  await userEvent.click(screen.getByRole('button', { name: 'Retry same decision' }));
  expect(decide).toHaveBeenCalledTimes(2);
  expect(decide.mock.calls[1]?.slice(0, 5)).toEqual(decide.mock.calls[0]?.slice(0, 5));
});

it('lets the owner dismiss while saving and recover the same in-flight decision', async () => {
  const decide = vi
    .spyOn(accessRequests, 'decide')
    .mockImplementation(() => new Promise<AgentAccessRequest>(() => {}));
  const user = userEvent.setup();
  show();
  await screen.findByText('Requested');
  await user.click(await screen.findByRole('button', { name: 'Skip' }));
  await screen.findByText('Skipping…');
  const close = screen.getByRole('button', { name: 'Close' });
  expect(close).toBeEnabled();
  await waitFor(() => expect(close).toHaveFocus());
  await user.click(close);
  await waitFor(() =>
    expect(screen.getByRole('button', { name: 'Review access request' })).toHaveFocus(),
  );
  const signal = decide.mock.calls[0]?.[5];
  expect(signal?.aborted).toBe(false);
  await user.keyboard('{Enter}');
  await screen.findByText('Skipping…');
  expect(decide).toHaveBeenCalledOnce();
});

it('returns focus to the conversation after a dismissed decision settles', async () => {
  let settle: () => void = () => {
    throw new Error('The decision has not started.');
  };
  const decide = vi.spyOn(accessRequests, 'decide').mockImplementation(
    () =>
      new Promise<AgentAccessRequest>((resolve) => {
        settle = () => resolve({ ...request, status: 'denied' });
      }),
  );
  const user = userEvent.setup();
  show();
  await screen.findByText('Requested');
  await user.click(await screen.findByRole('button', { name: 'Skip' }));
  await screen.findByText('Skipping…');
  await user.keyboard('{Escape}');
  const review = await screen.findByRole('button', { name: 'Review access request' });
  await waitFor(() => expect(review).toHaveFocus());
  settle();
  expect(await screen.findByText('Access skipped. No new access was granted.')).toBeVisible();
  expect(review).not.toBeInTheDocument();
  await waitFor(() => expect(screen.getByRole('heading', { name: 'Paper review' })).toHaveFocus());
  expect(decide).toHaveBeenCalledOnce();
});
