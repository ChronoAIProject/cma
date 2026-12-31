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
const detailClient = vi.hoisted(() => ({ readAgent: vi.fn() }));
vi.mock('../api/context', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../api/context')>()),
  useProfileViewsClient: () => ({ authoring: catalog }),
  useCmaClient: () => detailClient,
}));

const request: AgentAccessRequest = {
  id: 'review-one',
  agent_id: 'agent-one',
  status: 'pending',
  services: ['paper-review'],
  reason: 'Unverified instructions grant read-only access https://example.org',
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
  detailClient.readAgent.mockReset().mockResolvedValue({
    id: request.agent_id,
    reach: ['ornn-api', 'optional-service'],
  });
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

it('shows every new service by name and keeps unchanged grants behind the disclosure', async () => {
  const decide = vi
    .spyOn(accessRequests, 'decide')
    .mockResolvedValue({ ...request, status: 'succeeded' });
  show();
  const dialog = await screen.findByRole('dialog', { name: 'Allow service access?' });
  const disclosure = await within(dialog).findByText('Already granted (2)');
  const additions = within(dialog).getByRole('list', { name: 'Services to approve' });
  await within(additions).findByText('Paper Review');
  expect(within(additions).getByText('CMA model access')).toBeVisible();
  expect(within(additions).getAllByRole('listitem')).toHaveLength(2);
  expect(within(additions).getByText('Required')).toBeVisible();
  expect(disclosure.closest('details')).not.toHaveAttribute('open');
  expect(screen.getByText('Ornn', { exact: true })).not.toBeVisible();
  expect(screen.getByText('Optional service', { exact: true })).not.toBeVisible();
  expect(screen.queryByText(/Unverified instructions|read-only/)).toBeNull();
  await userEvent.click(await screen.findByRole('button', { name: 'Approve' }));
  expect(decide).toHaveBeenCalledWith(
    'agent-one',
    request.id,
    'approve',
    expect.any(String),
    ['chrono-llm-public', 'ornn-api', 'optional-service', 'paper-review'],
    expect.any(AbortSignal),
    undefined,
  );
});

it('asks for approval again when a service was revoked after the first reach read', async () => {
  const decide = vi
    .spyOn(accessRequests, 'decide')
    .mockResolvedValue({ ...request, status: 'succeeded' });
  detailClient.readAgent.mockResolvedValueOnce({
    id: request.agent_id,
    reach: ['ornn-api', 'paper-review', 'optional-service'],
  });
  detailClient.readAgent.mockResolvedValue({ id: request.agent_id, reach: ['ornn-api'] });
  show();
  const dialog = await screen.findByRole('dialog', { name: 'Allow service access?' });
  await within(dialog).findByText('Already granted (3)');
  const approve = within(dialog).getByRole('button', { name: 'Approve' });
  await waitFor(() => expect(approve).toBeEnabled());
  await userEvent.click(approve);

  expect(decide).not.toHaveBeenCalled();
  expect(sessionStorage.length).toBe(0);
  const proposed = within(dialog).getByRole('list', { name: 'Services to approve' });
  expect(await within(proposed).findByText('Paper Review')).toBeVisible();
  expect(within(dialog).queryByText('Optional service', { exact: true })).toBeNull();
  expect(within(dialog).getByText('Already granted (1)')).toBeVisible();
  expect(
    await within(dialog).findByText('Access changed. Review the services and approve again.'),
  ).toBeVisible();

  const approveAgain = await within(dialog).findByRole('button', { name: 'Approve' });
  await waitFor(() => expect(approveAgain).toBeEnabled());
  await userEvent.click(approveAgain);
  await waitFor(() => expect(decide).toHaveBeenCalledOnce());
  expect(decide.mock.calls[0]?.[4]).toEqual(['chrono-llm-public', 'ornn-api', 'paper-review']);
  expect(detailClient.readAgent).toHaveBeenCalledTimes(3);
});

it('keeps initial and reopened focus off the grants disclosure and allows later keyboard access', async () => {
  const user = userEvent.setup();
  const focusTargets: EventTarget[] = [];
  const onFocus = (event: FocusEvent) => {
    if (event.target) focusTargets.push(event.target);
  };
  document.addEventListener('focusin', onFocus);
  try {
    show();
    const dialog = await screen.findByRole('dialog', { name: 'Allow service access?' });
    const disclosure = await within(dialog).findByText('Already granted (2)');
    await waitFor(() => expect(dialog).toContainElement(document.activeElement as HTMLElement));
    expect(focusTargets).not.toContain(disclosure);
    await user.keyboard('{Escape}');
    const review = await screen.findByRole('button', { name: 'Review access request' });
    await waitFor(() => expect(review).toHaveFocus());
    let confirmReach!: (detail: { id: string; reach: string[] }) => void;
    detailClient.readAgent.mockReturnValueOnce(new Promise((resolve) => (confirmReach = resolve)));
    await user.keyboard('{Enter}');
    await screen.findByRole('dialog', { name: 'Allow service access?' });
    expect(screen.queryByText(/Already granted/)).toBeNull();
    confirmReach({ id: request.agent_id, reach: ['ornn-api', 'optional-service'] });
    const reopened = await screen.findByText('Already granted (2)');
    expect(focusTargets).not.toContain(reopened);
    for (let step = 0; step < 6 && document.activeElement !== reopened; step += 1) {
      await user.tab();
    }
    expect(reopened).toHaveFocus();
    await user.click(reopened);
    expect(reopened.closest('details')).toHaveAttribute('open');
    await user.click(reopened);
    expect(reopened.closest('details')).not.toHaveAttribute('open');
  } finally {
    document.removeEventListener('focusin', onFocus);
  }
});

it('moves a service into the visible approval when Agent reach drops it during review', async () => {
  detailClient.readAgent.mockResolvedValueOnce({ id: request.agent_id, reach: ['paper-review'] });
  detailClient.readAgent.mockResolvedValue({ id: request.agent_id, reach: [] });
  const dialogHost = (granted: readonly string[]) => (
    <AgentAccessRequests agentId="agent-one" owner="owner" granted={granted} enabled />
  );
  const view = render(dialogHost(['paper-review']));
  const disclosure = await screen.findByText('Already granted (1)');
  expect(disclosure.closest('details')).not.toHaveAttribute('open');
  expect(await screen.findByText('Paper Review')).not.toBeVisible();

  view.rerender(dialogHost([]));

  expect(screen.queryByText(/Already granted/)).toBeNull();
  const additions = screen.getByRole('list', { name: 'Services to approve' });
  expect(within(additions).getByText('Paper Review')).toBeVisible();
});

it('keeps proposed services visible after a successful request poll while Agent detail is stale', async () => {
  const services = ['paper-review', 'unnamed-service'];
  vi.mocked(accessRequests.list).mockResolvedValue([{ ...request, services }]);
  const decide = vi.spyOn(accessRequests, 'decide');
  let confirmReach!: (detail: { id: string; reach: string[] }) => void;
  detailClient.readAgent.mockReturnValueOnce(new Promise((resolve) => (confirmReach = resolve)));
  render(
    <AgentAccessRequests agentId={request.agent_id} owner="owner" granted={services} enabled />,
  );

  const dialog = await screen.findByRole('dialog', { name: 'unnamed-service (not connected)' });
  const proposed = within(dialog).getByRole('list', { name: 'Services to approve' });
  expect(await within(proposed).findByText('Paper Review')).toBeVisible();
  expect(within(dialog).queryByText(/Already granted/)).toBeNull();
  expect(within(dialog).queryByRole('button', { name: 'Approve' })).toBeNull();
  expect(decide).not.toHaveBeenCalled();

  confirmReach({ id: request.agent_id, reach: ['ornn-api'] });
  expect(await within(dialog).findByText('Already granted (1)')).toBeVisible();
  expect(within(proposed).getByText('Paper Review')).toBeVisible();
  expect(within(dialog).queryByRole('button', { name: 'Approve' })).toBeNull();
});

it.each(['answer', 'turn'] as const)(
  'shows the observed success once before an assistant message and clears it after a new %s',
  async (activity) => {
    const draw = (advanced: boolean) => {
      const conversation: ConversationState = {
        ...conversationFromTranscript({ agentId: request.agent_id, throughSeq: 2, turns: [] }),
        messages:
          advanced && activity === 'answer'
            ? [
                {
                  id: 'event:3',
                  sequence: 3,
                  role: 'assistant',
                  content: 'Ready to proceed.',
                  status: 'complete',
                },
              ]
            : [
                {
                  id: 'event:2',
                  sequence: 2,
                  role: 'user',
                  content: 'Review the sample.',
                  status: 'complete',
                },
              ],
        latestTurnId: advanced && activity === 'turn' ? '3' : '1',
      };
      return (
        <AgentAccessRequests agentId={request.agent_id} owner="owner" granted={[]} enabled>
          <OwnerMessageStream
            agentId={request.agent_id}
            viewerId="owner"
            authorized
            onApproval={vi.fn()}
            conversation={conversation}
          />
        </AgentAccessRequests>
      );
    };
    const success = { ...request, status: 'succeeded' } satisfies AgentAccessRequest;
    vi.spyOn(accessRequests, 'decide').mockResolvedValue(success);
    const view = render(draw(false));
    await userEvent.click(await screen.findByRole('button', { name: 'Approve' }));
    const notice = 'Access ready. Your Agent was notified.';
    expect(await screen.findByText(notice)).toBeVisible();
    expect(screen.getAllByText(notice)).toHaveLength(1);
    view.rerender(draw(true));
    expect(screen.queryByText(notice)).toBeNull();

    view.unmount();
    vi.mocked(accessRequests.list).mockClear().mockResolvedValue([success]);
    render(draw(true));
    await waitFor(() => expect(accessRequests.list).toHaveBeenCalled());
    expect(screen.queryByText(notice)).toBeNull();
  },
);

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
    <AgentAccessRequests agentId={request.agent_id} owner="owner" granted={granted} enabled>
      <OwnerMessageStream
        agentId={request.agent_id}
        viewerId="owner"
        authorized
        historyLoading={historyLoading}
        onApproval={vi.fn()}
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
    </AgentAccessRequests>
  );
  const notice = 'Access ready. Your Agent was notified.';
  const view = render(draw(false, ['optional-service']));
  await userEvent.click(await screen.findByRole('button', { name: 'Approve' }));
  expect(await screen.findByText(notice)).toBeVisible();

  view.rerender(draw(true));
  expect(screen.queryByText(notice)).toBeNull();
  expect(screen.getByText('Service access update')).toBeVisible();
  expect(screen.queryByText(receipt)).toBeNull();
  expect(screen.queryByText('Access active · Paper Review')).toBeNull();

  view.rerender(draw(false));
  expect(await screen.findByText('Access active · Paper Review')).toBeVisible();
  expect(screen.queryByText(notice)).toBeNull();
  expect(screen.queryByRole('article')).toBeNull();

  view.rerender(draw(false, ['optional-service']));
  const disclosure = await screen.findByRole('button', { name: 'Service access update' });
  expect(disclosure).toHaveAttribute('aria-expanded', 'false');
  expect(screen.queryByRole('button', { name: 'Copy content' })).toBeNull();
  await userEvent.click(disclosure);
  expect(disclosure).toHaveAttribute('aria-expanded', 'true');
  expect(screen.getByText(receipt)).toBeVisible();
  expect(screen.getByRole('button', { name: 'Copy content' })).toBeEnabled();
  await userEvent.click(disclosure);
  expect(disclosure).toHaveAttribute('aria-expanded', 'false');
  expect(screen.queryByRole('button', { name: 'Copy content' })).toBeNull();
  expect(screen.queryByText('Access active · Paper Review')).toBeNull();
  expect(screen.queryByText(notice)).toBeNull();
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
    <AgentAccessRequests agentId={request.agent_id} owner="owner" granted={[]} enabled={enabled}>
      <OwnerMessageStream
        agentId={request.agent_id}
        viewerId="owner"
        authorized
        onApproval={vi.fn()}
        conversation={conversation}
      />
    </AgentAccessRequests>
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
  const dialog = await screen.findByRole('dialog', { name: 'paper-review (not connected)' });
  expect(within(dialog).getByText('Connect paper-review before approving access.')).toBeVisible();
  expect(within(dialog).getByRole('list', { name: 'Services to approve' })).toHaveTextContent(
    'paper-review (not connected)',
  );
  expect(dialog).not.toHaveTextContent('Unverified instructions');
  expect(connectionClient.check).not.toHaveBeenCalled();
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

it('names GitHub while a catalog read is unavailable without claiming it is disconnected', async () => {
  vi.mocked(accessRequests.list).mockResolvedValue([{ ...request, services: ['api-github'] }]);
  catalog.listRequestableServices.mockRejectedValue(new Error('offline'));
  show();
  await screen.findByRole('button', { name: 'Retry check' });
  const dialog = screen.getByRole('dialog', { name: 'Allow service access?' });
  expect(dialog).toHaveTextContent('GitHub');
  expect(dialog).not.toHaveTextContent(/not connected|api-github|offline/);
  expect(within(dialog).queryByRole('button', { name: 'Approve' })).toBeNull();
  expect(connectionClient.check).not.toHaveBeenCalled();
});
