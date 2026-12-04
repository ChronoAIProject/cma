import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import { AgentSurface } from './AgentSurface';
import { useAgentController } from './controller';
import { json, queuedPage } from './transport/controller.fixture';
import { agentClient } from '../test/agent';
import { status } from './transport/queuedReconciliation.fixture';
import {
  bubbles,
  click,
  deferred,
  optimisticSetup,
  setup,
} from './AgentSurface.optimistic.fixture';

optimisticSetup();
afterEach(() => vi.useRealTimers());

it('restores an untouched draft after definite refusal without presenting it as uncertain', async () => {
  const { h, field } = await setup();
  const response = deferred<Response>();
  h.post.mockReturnValueOnce(response.promise);
  click();
  expect(field).toHaveValue('');
  await waitFor(() => expect(h.post).toHaveBeenCalledOnce());
  await act(async () =>
    response.resolve(
      new Response(
        JSON.stringify({
          error: {
            type: 'invalid_request_error',
            message: 'Invalid input',
            code: 'invalid_response_input',
            param: 'input',
          },
        }),
        { status: 422, headers: { 'content-type': 'application/json' } },
      ),
    ),
  );
  await waitFor(() =>
    expect(screen.getByText('Not sent', { selector: '.message__delivery' })).toBeInTheDocument(),
  );
  expect(field).toHaveValue('Immediate local message');
  expect(screen.queryByRole('button', { name: 'Recover pending request' })).not.toBeInTheDocument();
  expect(bubbles('Immediate local message')).toHaveLength(1);
  expect(h.post).toHaveBeenCalledOnce();
});

it('keeps a new draft when the outgoing input is refused and retains that input in its failure row', async () => {
  const { h, field } = await setup();
  const response = deferred<Response>();
  h.post.mockReturnValueOnce(response.promise);
  click();
  expect(field).toHaveValue('');
  fireEvent.change(field, { target: { value: 'My next draft' } });
  await waitFor(() => expect(h.post).toHaveBeenCalledOnce());
  await act(async () =>
    response.resolve(
      new Response(
        JSON.stringify({
          error: {
            type: 'invalid_request_error',
            message: 'Invalid input',
            code: 'invalid_response_input',
            param: 'input',
          },
        }),
        { status: 422, headers: { 'content-type': 'application/json' } },
      ),
    ),
  );
  await screen.findByText('Not sent', { selector: '.message__delivery' });
  expect(field).toHaveValue('My next draft');
  expect(bubbles('Immediate local message')).toHaveLength(1);
  expect(h.post).toHaveBeenCalledOnce();
  click();
  await screen.findByText('Sent', { selector: '.message__delivery' });
  expect(bubbles('Immediate local message')).toHaveLength(1);
  expect(within(bubbles('Immediate local message')[0]!).getByText('Not sent')).toBeInTheDocument();
  expect(bubbles('My next draft')).toHaveLength(1);
  expect(h.post).toHaveBeenCalledTimes(2);
});

it('keeps a legacy ambiguous submission unconfirmed with its draft intact and no automatic retry', async () => {
  const request = deferred<void>();
  const runAgent = vi.fn(() => request.promise);
  const client = agentClient({ runAgent });
  function LegacyAgent() {
    const controller = useAgentController(client, 'agt_1');
    return (
      <CmaClientProvider client={client}>
        <AgentSurface
          agentId="agt_1"
          viewerId="alice"
          lifecycleClient={client}
          controller={controller}
          detailsOpen={false}
          onDetailsOpenChange={() => {}}
          onNavigate={() => {}}
        />
      </CmaClientProvider>
    );
  }
  render(<LegacyAgent />);
  const field = await screen.findByRole('textbox', { name: 'Message' });
  fireEvent.change(field, { target: { value: 'Legacy input\nwith a second line' } });
  await waitFor(() => expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled());
  click();
  const pending = screen.getAllByRole('article', { name: 'You' }).at(-1)!;
  expect(pending.querySelector('p')?.textContent).toBe('Legacy input\nwith a second line');
  expect(screen.getByText('Sending…', { selector: '.message__delivery' })).toBeInTheDocument();
  await waitFor(() => expect(runAgent).toHaveBeenCalledOnce());
  await act(async () => request.reject(new TypeError('Lost response before first event')));
  expect(
    screen.getByText('Awaiting confirmation', { selector: '.message__delivery' }),
  ).toBeInTheDocument();
  expect(
    screen.queryByText('Not sent', { selector: '.message__delivery' }),
  ).not.toBeInTheDocument();
  expect(field).toHaveValue('Legacy input\nwith a second line');
  expect(runAgent).toHaveBeenCalledOnce();
});

it('replaces a discovered then absent admitted message with its expiry explanation through the real controller', async () => {
  const { h } = await setup();
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date', 'performance'] });
  h.listQueued.mockImplementation(async () => json(queuedPage('Immediate local message')));
  await act(async () => click());
  expect(screen.getByText('Sent', { selector: '.message__delivery' })).toBeInTheDocument();
  await act(() => vi.advanceTimersByTimeAsync(100));
  expect(h.listQueued.mock.calls.length).toBeGreaterThan(1);
  expect(bubbles('Immediate local message')).toHaveLength(1);
  h.listQueued.mockImplementation(async () =>
    json({ object: 'cma.agent.queued_inputs', agent_id: 'agt_1', data: [], next_after: null }),
  );
  const originalFetch = h.fetch.getMockImplementation()!;
  h.fetch.mockImplementation((url, init) =>
    String(url).endsWith('/commands/cmd_1')
      ? Promise.resolve(json(status(1, 'expired')))
      : originalFetch(url, init),
  );
  fireEvent(window, new Event('focus'));
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(screen.getByText('Expired before starting')).toBeInTheDocument();
  expect(bubbles('Immediate local message')).toHaveLength(1);
  expect(screen.queryByText('Sent', { selector: '.message__delivery' })).not.toBeInTheDocument();
  expect(h.post).toHaveBeenCalledOnce();
});
