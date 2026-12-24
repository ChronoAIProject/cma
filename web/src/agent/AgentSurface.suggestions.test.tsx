import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { connectionClient } from '../connections/client';
import { accessRequests } from './accessRequests';
import { AgentSurface } from './AgentSurface';
import { useAgentController } from './controller';
import {
  accepted,
  harness,
  item,
  json,
  page,
  completedInputReceipt,
} from './transport/controller.fixture';
import type { SuggestedReplySet } from './suggestions';
import userEvent from '@testing-library/user-event';

beforeEach(() => {
  sessionStorage.clear();
  vi.spyOn(connectionClient, 'check').mockResolvedValue({
    owner: 'alice',
    ready: true,
    checked_at: '2026-11-03T00:00:00Z',
    services: [],
  });
  vi.spyOn(accessRequests, 'list').mockResolvedValue([]);
});
afterEach(() => vi.restoreAllMocks());

async function setup(legacy = false, suggestedReplies?: SuggestedReplySet, lostSettings = false) {
  const fixture = harness();
  if (lostSettings) {
    Object.assign(fixture.client, {
      readAgentSettings: async () => ({
        model: 'first',
        reasoning_effort: 'high',
        permission_mode: 'guarded',
      }),
      readAgentModels: async () => [{ id: 'second', label: 'Second', available: true }],
      updateAgentSettings: vi.fn().mockRejectedValue(new Error('Lost reply')),
    });
  }
  if (legacy) {
    fixture.eligibility.mockResolvedValue(
      json({
        object: 'cma.ui.transport',
        schema_version: 1,
        enabled: false,
        selection: 'new_tabs',
        input: 'responses_v2',
        snapshot_schema: 1,
        event_schema: 1,
        control_schema: 1,
        live_fragments: true,
        snapshot: '/api/v2/agents/{agent_id}/events/snapshot',
        events: '/api/v2/agents/{agent_id}/events',
        controls: '/api/v2/agents/{agent_id}/responses/{response_id}/controls',
        command_status: '/api/v2/commands/{command_id}',
      }),
    );
    fixture.client.readAgentTranscript = async () => ({
      agentId: 'agt_1',
      throughSeq: 4,
      turns: [
        {
          turnSequence: 1,
          startedAt: '2026-11-03T00:00:00Z',
          ownerMessage: 'Compare PostgreSQL and SQLite.',
          agentMessages: ['The comparison is complete.'],
          outcome: { type: 'completed' },
          messages: [
            {
              sequence: 2,
              role: 'user',
              content: 'Compare PostgreSQL and SQLite.',
              appendedAt: '2026-11-03T00:00:00Z',
            },
            {
              sequence: 3,
              role: 'assistant',
              content: 'The comparison is complete.',
              appendedAt: '2026-11-03T00:00:00Z',
            },
          ],
        },
      ],
    });
    fixture.client.readAgentEvents = async () => ({ items: [] });
    fixture.client.replayAgent = async (_agent, options) =>
      new Promise<void>((resolve) => {
        options.signal?.addEventListener('abort', () => resolve(), { once: true });
      });
    fixture.client.runAgent = (request, options) => fixture.sdk.agui.run(request, options);
    const fetch = fixture.fetch.getMockImplementation()!;
    fixture.fetch.mockImplementation((input, init) =>
      String(input) === '/api/v1/agui/run' ? fixture.post(init) : fetch(input, init),
    );
  }
  fixture.snapshot.mockImplementation(async () =>
    json(
      page(
        [
          item(1, { type: 'turn_started', turn_sequence: 1 }),
          item(2, { type: 'message', role: 'user', content: 'Compare PostgreSQL and SQLite.' }),
          item(3, {
            type: 'message',
            role: 'assistant',
            content: 'PostgreSQL supports concurrent writers; SQLite suits local storage.',
          }),
          item(4, { type: 'turn_completed', turn_sequence: 1 }),
        ],
        4,
      ),
    ),
  );
  function Conversation({
    viewer = 'alice',
    provided = suggestedReplies,
    accessUncertain = false,
  }: {
    viewer?: string;
    provided?: SuggestedReplySet | null;
    accessUncertain?: boolean;
  }) {
    const controller = useAgentController(fixture.client, 'agt_1', { viewerId: viewer });
    return (
      <CmaClientProvider client={fixture.client}>
        <AgentSurface
          suggestedReplies={provided}
          accessUncertain={accessUncertain}
          agentId="agt_1"
          viewerId={viewer}
          lifecycleClient={fixture.client}
          controller={controller}

          onNavigate={() => {}}
        />
      </CmaClientProvider>
    );
  }
  const view = render(<Conversation />);
  const field = await screen.findByRole('textbox', { name: 'Message' });
  fireEvent.change(field, { target: { value: 'Keep the budget limit.' } });
  const suggestion = await screen.findByRole('button', {
    name: 'Add explicit comparison criteria and explain the trade-offs.',
  });
  return {
    fixture,
    field,
    suggestion,
    replaceSuggestions: (provided: SuggestedReplySet | null) =>
      view.rerender(<Conversation provided={provided} />),
    loseAccess: () => view.rerender(<Conversation accessUncertain />),
    changeViewer: (viewer: string) => view.rerender(<Conversation viewer={viewer} />),
    remount: () => {
      view.unmount();
      return render(<Conversation />);
    },
  };
}

const group = () => screen.getByRole('region', { name: 'Next you can ask' });

it('unlocks a suggestion blocked by an unconfirmed model and keeps the manual draft', async () => {
  const user = userEvent.setup();
  const { fixture, field, suggestion } = await setup(false, undefined, true);
  await user.click(await screen.findByRole('button', { name: /^Model and reasoning effort:/ }));
  await user.click(await screen.findByRole('radio', { name: 'Second' }));
  await user.keyboard('{Escape}');
  await screen.findByRole('button', { name: 'Retry settings update' });
  await user.click(suggestion);
  expect(fixture.post).not.toHaveBeenCalled();
  expect(field).toHaveValue('Keep the budget limit.');
  expect(suggestion).toBeEnabled();
  expect(screen.getByText('Suggestion not sent. Try again.')).toBeVisible();
});

it('recovers a double-clicked suggestion with its original request while retaining the manual draft', async () => {
  const { fixture, field, suggestion } = await setup();
  fixture.post.mockRejectedValueOnce(new TypeError('Response lost'));
  fireEvent.click(suggestion);
  fireEvent.click(suggestion);
  expect(within(group()).getByRole('status')).toHaveTextContent('Sending suggestion');
  const recover = await screen.findByRole('button', { name: 'Try again' });
  expect(screen.getByText('Awaiting confirmation')).toBeVisible();
  expect(within(group()).getByRole('status')).toHaveTextContent('Awaiting confirmation.');
  expect(field).toHaveValue('Keep the budget limit.');
  expect(suggestion).toBeDisabled();
  const original = fixture.post.mock.calls[0]![0]!;
  expect(JSON.parse(String(original.body))).toEqual({
    input: 'Add explicit comparison criteria and explain the trade-offs.',
    stream: true,
    answer_context: { turn_sequence: 1, answer_sequence: 3 },
  });
  fixture.inputReceipt.mockImplementationOnce(async () => completedInputReceipt());
  fireEvent.click(recover);
  await waitFor(() =>
    expect(screen.queryByRole('region', { name: 'Next you can ask' })).not.toBeInTheDocument(),
  );
  expect(fixture.post).toHaveBeenCalledOnce();
  expect(fixture.inputReceipt.mock.lastCall![0]!.body).toBe(original.body);
  expect(new Headers(fixture.inputReceipt.mock.lastCall![0]!.headers).get('Idempotency-Key')).toBe(
    new Headers(original.headers).get('Idempotency-Key'),
  );
  await act(async () => {
    fixture.durable(5, { type: 'turn_started', turn_sequence: 5 });
    fixture.durable(
      6,
      {
        type: 'message',
        role: 'user',
        content: 'Add explicit comparison criteria and explain the trade-offs.',
      },
      null,
      'cmd_1',
    );
  });
  const messages = screen
    .getAllByRole('article', { name: 'You' })
    .filter((message) =>
      within(message).queryByText('Add explicit comparison criteria and explain the trade-offs.'),
    );
  expect(messages).toHaveLength(1);
  expect(field).toHaveValue('Keep the budget limit.');
});

it('allows the same visible suggestion to be retried after a definitive refusal', async () => {
  const { fixture, field, suggestion } = await setup();
  fixture.post.mockResolvedValueOnce(
    json(
      {
        error: {
          type: 'invalid_request_error',
          code: 'invalid_response_input',
          message: 'Input refused',
          param: 'input',
        },
      },
      422,
    ),
  );
  fireEvent.click(suggestion);
  await screen.findByText('Not sent');
  expect(within(group()).getByRole('status')).toHaveTextContent('Suggestion not sent. Try again.');
  await waitFor(() => expect(suggestion).toBeEnabled());
  fireEvent.click(suggestion);
  await waitFor(() =>
    expect(screen.queryByRole('region', { name: 'Next you can ask' })).not.toBeInTheDocument(),
  );
  expect(field).toHaveValue('Keep the budget limit.');
  expect(JSON.parse(String(fixture.post.mock.calls[1]![0]!.body)).input).toBe(
    'Add explicit comparison criteria and explain the trade-offs.',
  );
});

it('removes a suggestion when another tab has invalidated its answer at admission', async () => {
  const { fixture, field, suggestion } = await setup();
  fixture.post.mockResolvedValueOnce(
    json(
      {
        error: {
          type: 'invalid_request_error',
          code: 'agent_command_not_admissible',
          message: 'This answer has changed.',
          param: 'answer_context',
        },
      },
      409,
    ),
  );
  fireEvent.click(suggestion);
  await screen.findByText('Not sent');
  expect(screen.queryByRole('region', { name: 'Next you can ask' })).not.toBeInTheDocument();
  expect(field).toHaveValue('Keep the budget limit.');
});

it('leaves manual sending available when the selected server cannot admit scoped suggestions', async () => {
  const { fixture, field, suggestion } = await setup();
  fixture.post.mockResolvedValueOnce(
    json(
      {
        error: {
          type: 'invalid_request_error',
          code: 'responses_field_unsupported',
          message: 'This field is outside the streaming Responses subset.',
          param: 'answer_context',
        },
      },
      422,
    ),
  );
  fireEvent.click(suggestion);
  await screen.findByText(
    'Suggested replies are unavailable on this server. Continue in the message composer.',
  );
  expect(screen.queryByRole('region', { name: 'Next you can ask' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Try again' })).not.toBeInTheDocument();
  expect(field).toHaveValue('Keep the budget limit.');
  fixture.post.mockResolvedValueOnce(accepted());
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }));
  await waitFor(() => expect(fixture.post).toHaveBeenCalledTimes(2));
  expect(JSON.parse(String(fixture.post.mock.calls[1]![0]!.body))).toEqual({
    input: 'Keep the budget limit.',
    stream: true,
  });
});

it('does not restore the previous answer suggestions when a newer empty turn fails', async () => {
  const { fixture, field } = await setup();
  await act(async () => {
    fixture.durable(5, { type: 'turn_started', turn_sequence: 5 });
    fixture.durable(6, {
      type: 'turn_failed',
      turn_sequence: 5,
      failure: { class: 'runtime', detail: 'Unavailable' },
    });
  });
  expect(screen.queryByRole('region', { name: 'Next you can ask' })).not.toBeInTheDocument();
  expect(field).toHaveValue('Keep the budget limit.');
});

it('recovers an AG-UI suggestion using the same key, scope and visible text', async () => {
  const { fixture, field, suggestion } = await setup(true);
  fixture.post.mockRejectedValueOnce(new TypeError('Receipt lost'));
  fireEvent.click(suggestion);
  await screen.findByText('Awaiting confirmation');
  const recovery = await screen.findByRole('button', { name: 'Try again' });
  const original = fixture.post.mock.calls[0]![0]!;
  fixture.inputReceipt.mockImplementationOnce(async () =>
    json({ threadId: 'agt_1', runId: '5', status: 'completed' }),
  );
  fireEvent.click(recovery);
  await waitFor(() => expect(fixture.inputReceipt).toHaveBeenCalledTimes(2));
  expect(fixture.post).toHaveBeenCalledOnce();
  expect(fixture.inputReceipt.mock.lastCall![0]!.body).toBe(original.body);
  expect(new Headers(fixture.inputReceipt.mock.lastCall![0]!.headers).get('Idempotency-Key')).toBe(
    new Headers(original.headers).get('Idempotency-Key'),
  );
  expect(JSON.parse(String(original.body)).forwardedProps).toEqual({
    answerContext: { turn_sequence: 1, answer_sequence: 3 },
  });
  expect(field).toHaveValue('Keep the budget limit.');
});

it('keeps a lost suggestion receipt locked after refreshing the conversation', async () => {
  const { fixture, suggestion, remount } = await setup();
  fixture.post.mockRejectedValueOnce(new TypeError('Receipt lost'));
  fireEvent.click(suggestion);
  await screen.findByText('Awaiting confirmation');
  remount();
  const restored = await screen.findByRole('button', {
    name: 'Add explicit comparison criteria and explain the trade-offs.',
  });
  expect(restored).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Try again' })).toBeEnabled();
});

it('keeps the accepted answer suggestion collapsed after refreshing the conversation', async () => {
  const { suggestion, remount } = await setup();
  fireEvent.click(suggestion);
  await waitFor(() =>
    expect(screen.queryByRole('region', { name: 'Next you can ask' })).not.toBeInTheDocument(),
  );
  remount();
  await screen.findByText('PostgreSQL supports concurrent writers; SQLite suits local storage.');
  expect(screen.queryByRole('region', { name: 'Next you can ask' })).not.toBeInTheDocument();
});

it('keeps an accepted AG-UI suggestion collapsed while refreshed history still shows its old answer', async () => {
  const { fixture, suggestion, remount } = await setup(true);
  fixture.post.mockResolvedValueOnce(
    new Response(
      [
        { type: 'RUN_STARTED', threadId: 'agt_1', runId: '5' },
        { type: 'RUN_FINISHED', threadId: 'agt_1', runId: '5' },
      ]
        .map((event) => `data: ${JSON.stringify(event)}\n\n`)
        .join(''),
      { headers: { 'content-type': 'text/event-stream' } },
    ),
  );
  fireEvent.click(suggestion);
  await waitFor(() =>
    expect(screen.queryByRole('region', { name: 'Next you can ask' })).not.toBeInTheDocument(),
  );
  remount();
  await screen.findByText('The comparison is complete.');
  await waitFor(() => expect(screen.getByRole('textbox', { name: 'Message' })).toBeEnabled());
  expect(screen.queryByRole('region', { name: 'Next you can ask' })).not.toBeInTheDocument();
});

it('ignores the old suggestion when the viewer changes before its receipt', async () => {
  const { fixture, suggestion, changeViewer } = await setup();
  let release!: (response: Response) => void;
  fixture.post.mockImplementationOnce(
    () =>
      new Promise<Response>((resolve) => {
        release = resolve;
      }),
  );
  fireEvent.click(suggestion);
  await waitFor(() => expect(fixture.post).toHaveBeenCalledOnce());
  fixture.currentUser.mockResolvedValue('bob');
  changeViewer('bob');
  await act(async () => {
    release(accepted());
  });
  expect(screen.queryByRole('region', { name: 'Next you can ask' })).not.toBeInTheDocument();
  expect(
    screen.queryByText('Add explicit comparison criteria and explain the trade-offs.'),
  ).not.toBeInTheDocument();
});

it('does not offer a template for a completed unrelated follow-up', async () => {
  const { fixture, field } = await setup();
  await act(async () => {
    fixture.durable(5, { type: 'turn_started', turn_sequence: 5 });
    fixture.durable(6, { type: 'message', role: 'user', content: 'Hello.' });
    fixture.durable(7, { type: 'message', role: 'assistant', content: 'Hello there.' });
    fixture.durable(8, { type: 'turn_completed', turn_sequence: 5 });
  });
  expect(screen.queryByRole('region', { name: 'Next you can ask' })).not.toBeInTheDocument();
  expect(field).toBeEnabled();
  expect(field).toHaveValue('Keep the budget limit.');
});

it('sends a suggestion beside a manual message without an answer, each with its own key', async () => {
  const { fixture, suggestion } = await setup();
  fixture.post.mockRejectedValueOnce(new TypeError('Receipt lost'));
  fireEvent.click(screen.getByRole('button', { name: 'Send message' }));
  await screen.findByText('Awaiting confirmation');
  await waitFor(() => expect(suggestion).toBeEnabled());
  fireEvent.click(suggestion);
  await waitFor(() => expect(fixture.post).toHaveBeenCalledTimes(2));
  const [first, second] = fixture.post.mock.calls.map(([init]) => ({
    key: new Headers(init!.headers).get('Idempotency-Key'),
    body: JSON.parse(String(init!.body)),
  }));
  expect(second!.key).not.toBe(first!.key);
  // If the first one did arrive, the server refuses this one, because the conversation went on.
  expect(second!.body.answer_context).toEqual({ turn_sequence: 1, answer_sequence: 3 });
  expect(screen.getByText('Awaiting confirmation')).toBeVisible();
});

it('renders three scoped candidates and sends the keyboard-selected full text without trimming', async () => {
  const visible = 'Keep all constraints.\nExplain the cost of café hosting.  ';
  const { fixture, field } = await setup(false, {
    id: 'bounded-fixture',
    viewerId: 'alice',
    agentId: 'agt_1',
    answerId: 'event:3',
    scope: { turn_sequence: 1, answer_sequence: 3 },
    source: { kind: 'template', version: 'bounded-fixture-v1' },
    items: [
      {
        id: 'criteria',
        rank: 0,
        text: 'Add explicit comparison criteria and explain the trade-offs.',
      },
      { id: 'limits', rank: 1, text: 'List the stated limits.' },
      { id: 'cost', rank: 2, text: visible },
    ],
  });
  const buttons = within(group()).getAllByRole('button');
  expect(buttons).toHaveLength(6);
  expect(
    within(group()).getAllByRole('button', { name: /Edit suggestion \d before sending/ }),
  ).toHaveLength(3);
  const selected = within(group()).getByRole('button', { name: /Keep all constraints/ });
  expect(selected).toHaveTextContent('Explain the cost of café hosting.');
  selected.focus();
  await userEvent.setup().keyboard('{Enter}');
  await waitFor(() => expect(fixture.post).toHaveBeenCalledOnce());
  expect(JSON.parse(String(fixture.post.mock.calls[0]![0]!.body)).input).toBe(visible);
  expect(field).toHaveValue('Keep the budget limit.');
});

it('keeps the answer and manual draft usable when a supplied suggestion set is invalid or unavailable', async () => {
  const { field, replaceSuggestions } = await setup();
  replaceSuggestions({
    viewerId: 'alice',
    agentId: 'agt_1',
    answerId: 'event:3',
  } as SuggestedReplySet);
  expect(screen.queryByRole('region', { name: 'Next you can ask' })).not.toBeInTheDocument();
  expect(
    screen.getByText('PostgreSQL supports concurrent writers; SQLite suits local storage.'),
  ).toBeVisible();
  expect(field).toBeEnabled();
  expect(field).toHaveValue('Keep the budget limit.');
  replaceSuggestions(null);
  expect(screen.queryByRole('region', { name: 'Next you can ask' })).not.toBeInTheDocument();
  expect(field).toBeEnabled();
});

it('removes the send entry when conversation access becomes uncertain', async () => {
  const { field, fixture, loseAccess } = await setup();
  loseAccess();
  expect(screen.queryByRole('region', { name: 'Next you can ask' })).not.toBeInTheDocument();
  expect(field).toHaveValue('Keep the budget limit.');
  expect(fixture.post).not.toHaveBeenCalled();
});
