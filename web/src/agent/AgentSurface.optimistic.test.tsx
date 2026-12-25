import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { connectionClient, type ConnectionReport } from '../connections/client';
import { accepted, binding, item, json, page, queuedPage } from './transport/controller.fixture';
import { agentTransportJournal } from './transport/journal';
import { status, unavailable } from './transport/queuedReconciliation.fixture';
import {
  bubbles,
  click,
  deferred,
  optimisticSetup,
  setup,
} from './AgentSurface.optimistic.fixture';

optimisticSetup();

it('does not flash a queue card when discovery finishes before the idle Send receipt', async () => {
  const { h } = await setup();
  const response = deferred<Response>();
  h.post.mockReturnValueOnce(response.promise);
  click();
  await waitFor(() => expect(h.post).toHaveBeenCalledOnce());
  const reads = h.listQueued.mock.calls.length;
  const discovery = deferred<Response>();
  h.listQueued.mockReturnValueOnce(discovery.promise);
  await act(async () => h.durable(1, { type: 'status_changed', from: 'ready', to: 'working' }));
  await waitFor(() => expect(h.listQueued).toHaveBeenCalledTimes(reads + 1), { timeout: 3000 });
  await act(async () => discovery.resolve(json(queuedPage('Immediate local message'))));
  expect(document.querySelector('.queued-messages')).toBeNull();
  expect(bubbles('Immediate local message')).toHaveLength(1);
  await act(async () => h.durable(2, { type: 'turn_started', turn_sequence: 1 }, binding));
  expect(document.querySelector('.queued-messages')).toBeNull();
  expect(bubbles('Immediate local message')).toHaveLength(1);
  await act(async () => response.resolve(accepted()));
  await screen.findByText('Sent', { selector: '.message__delivery' });
  expect(document.querySelector('.queued-messages')).toBeNull();
  expect(bubbles('Immediate local message')).toHaveLength(1);
});

it('keeps idle input in one ordinary bubble through queued discovery and its own turn startup', async () => {
  const { h, field } = await setup();
  h.listQueued.mockImplementation(async () => json(queuedPage('Immediate local message')));
  const reads = h.listQueued.mock.calls.length;
  click();
  await waitFor(() => expect(field).toHaveValue(''));
  await waitFor(() => expect(h.listQueued.mock.calls.length).toBeGreaterThan(reads));
  expect(screen.queryByRole('region', { name: 'Queued messages' })).not.toBeInTheDocument();
  expect(document.querySelector('.queued-messages')).toBeNull();
  expect(bubbles('Immediate local message')).toHaveLength(1);
  expect(screen.getByText('Sent', { selector: '.message__delivery' })).toBeInTheDocument();

  await act(async () => h.durable(1, { type: 'turn_started', turn_sequence: 1 }, binding));
  expect(document.querySelector('.queued-messages')).toBeNull();
  expect(bubbles('Immediate local message')).toHaveLength(1);
  const nextReads = h.listQueued.mock.calls.length;
  await act(async () => {
    h.durable(2, { type: 'message', role: 'user', content: 'Immediate local message' });
    h.durable(3, { type: 'turn_completed', turn_sequence: 1 });
  });
  await waitFor(() => expect(h.listQueued.mock.calls.length).toBeGreaterThan(nextReads));
  expect(document.querySelector('.queued-messages')).toBeNull();
  expect(bubbles('Immediate local message')).toHaveLength(1);
  expect(h.post).toHaveBeenCalledOnce();
});

it('retains a previously completed input from another tab while Send awaits its receipt', async () => {
  const older = 'Message from another tab';
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  const prior = { commandId: 'cmd_1', responseId: 'resp_1' };
  journal.select(true);
  journal.queuedInputs.remember(
    [{ ...prior, delivered: true, outcome: { kind: 'completed', terminal: true } }],
    [],
    new Map([[prior.commandId, { ...prior, text: older, revision: 7 }]]),
  );
  const { h } = await setup();
  await screen.findByText('Sent', { selector: '.message__delivery' });
  expect(bubbles(older)).toHaveLength(1);

  const receipt = deferred<Response>();
  h.post.mockReturnValueOnce(receipt.promise);
  click();
  await waitFor(() => expect(h.post).toHaveBeenCalledOnce());
  expect(screen.getByText(older, { exact: true })).toBeVisible();
  expect(bubbles('Immediate local message')).toHaveLength(1);
  await act(async () =>
    receipt.resolve(
      new Response(new ReadableStream(), {
        headers: {
          'content-type': 'text/event-stream',
          'x-cma-response-id': 'resp_2',
          'x-cma-command-id': 'cmd_2',
        },
      }),
    ),
  );
  expect(bubbles(older)).toHaveLength(1);
  expect(bubbles('Immediate local message')).toHaveLength(1);
});

it('skips the per-message catalog wait, retains identity and acknowledgement gates, and merges exactly once', async () => {
  const { h, field } = await setup();
  const connections = deferred<ConnectionReport>();
  vi.mocked(connectionClient.check).mockReturnValueOnce(connections.promise);
  const initialChecks = vi.mocked(connectionClient.check).mock.calls.length;
  const identity = deferred<string>();
  h.currentUser.mockReturnValueOnce(identity.promise);
  const response = deferred<Response>();
  h.post.mockReturnValueOnce(response.promise);
  click();
  expect(bubbles('Immediate local message')).toHaveLength(1);
  expect(screen.getByText('Sending…', { selector: '.message__delivery' })).toBeInTheDocument();
  expect(h.post).not.toHaveBeenCalled();
  expect(field).toHaveValue('');
  expect(connectionClient.check).toHaveBeenCalledTimes(initialChecks);
  click();
  expect(h.post).not.toHaveBeenCalled();
  expect(bubbles('Immediate local message')).toHaveLength(1);
  await act(async () => identity.resolve('alice'));
  expect(h.post).toHaveBeenCalledOnce();
  expect(screen.getByText('Sending…', { selector: '.message__delivery' })).toBeInTheDocument();
  expect(screen.queryByLabelText('Pending request')).not.toBeInTheDocument();
  expect(screen.queryByText('We can’t confirm this message arrived')).not.toBeInTheDocument();
  expect(screen.queryByText('Sent', { selector: '.message__delivery' })).not.toBeInTheDocument();
  await act(async () => response.resolve(accepted()));
  await waitFor(() => expect(field).toHaveValue(''));
  expect(screen.getByText('Sent', { selector: '.message__delivery' })).toBeInTheDocument();
  expect(screen.queryByLabelText('Pending request')).not.toBeInTheDocument();
  await act(async () => {
    h.durable(1, { type: 'turn_started', turn_sequence: 1 }, binding);
    h.durable(2, { type: 'message', role: 'user', content: 'Immediate local message' });
  });
  expect(bubbles('Immediate local message')).toHaveLength(1);
  expect(screen.queryByText('Sent', { selector: '.message__delivery' })).not.toBeInTheDocument();
  expect(h.post).toHaveBeenCalledOnce();
  expect(connectionClient.check).toHaveBeenCalledTimes(initialChecks);
});

it('retains exact command ownership through completion before acknowledgement and never matches old identical text', async () => {
  const { h, field } = await setup();
  await act(async () => {
    h.durable(
      1,
      { type: 'turn_started', turn_sequence: 1 },
      { ...binding, command_id: 'old_command', response_id: 'old_response' },
    );
    h.durable(2, { type: 'message', role: 'user', content: 'Immediate local message' });
    h.durable(3, { type: 'turn_completed', turn_sequence: 1 });
  });
  const response = deferred<Response>();
  h.post.mockReturnValueOnce(response.promise);
  click();
  expect(bubbles('Immediate local message')).toHaveLength(2);
  await waitFor(() => expect(h.post).toHaveBeenCalledOnce());
  await act(async () => {
    h.durable(4, { type: 'turn_started', turn_sequence: 4 }, { ...binding, turn_sequence: 4 });
    h.durable(5, { type: 'message', role: 'user', content: 'Immediate local message' });
    h.durable(6, { type: 'turn_completed', turn_sequence: 4 });
    response.resolve(accepted());
  });
  await waitFor(() => expect(field).toHaveValue(''));
  expect(bubbles('Immediate local message')).toHaveLength(2);
  expect(
    screen.queryByText('Sending…', { selector: '.message__delivery' }),
  ).not.toBeInTheDocument();
});

it('preserves the draft and original request through a lost acknowledgement, reload and explicit recovery', async () => {
  const { h, field, view, Agent } = await setup();
  h.post.mockRejectedValueOnce(new TypeError('Network unavailable'));
  click();
  expect(bubbles('Immediate local message')).toHaveLength(1);
  await waitFor(() =>
    expect(
      screen.getByText('Awaiting confirmation', { selector: '.message__delivery' }),
    ).toBeInTheDocument(),
  );
  expect(within(screen.getByLabelText('Pending request')).getByRole('alert')).toBeInTheDocument();
  expect(await screen.findByText('We can’t confirm this message arrived')).toBeInTheDocument();
  expect(field).toHaveValue('Immediate local message');
  expect(h.post).toHaveBeenCalledOnce();
  const original = h.post.mock.calls[0]![0]!;
  const reads = h.inputReceipt.mock.calls.length;
  view.unmount();
  render(<Agent />);
  await screen.findByText('Awaiting confirmation', { selector: '.message__delivery' });
  expect(bubbles('Immediate local message')).toHaveLength(1);
  const recover = await screen.findByRole('button', { name: 'Recover pending request' });
  h.inputReceipt.mockImplementationOnce(async () => json(status(1, 'completed')));
  fireEvent.click(recover);
  await waitFor(() => expect(recover).not.toBeInTheDocument());
  await act(async () => {
    h.durable(1, { type: 'turn_started', turn_sequence: 1 }, binding);
    h.durable(2, { type: 'message', role: 'user', content: 'Immediate local message' });
  });
  expect(h.post).toHaveBeenCalledOnce();
  expect(h.inputReceipt.mock.calls.length).toBeGreaterThan(reads);
  for (const [lookup] of h.inputReceipt.mock.calls) {
    expect(lookup?.body).toBe(original.body);
    expect(new Headers(lookup?.headers).get('idempotency-key')).toBe(
      new Headers(original.headers).get('idempotency-key'),
    );
  }
  expect(bubbles('Immediate local message')).toHaveLength(1);
});

it('restores a committed artifact request after reopen without submitting it again', async () => {
  const { h, view, Agent } = await setup();
  const bytes = new TextEncoder().encode('Verified artifact revision');
  const digest = await crypto.subtle.digest('SHA-256', bytes);
  const sha256 = Array.from(new Uint8Array(digest), (byte) =>
    byte.toString(16).padStart(2, '0'),
  ).join('');
  const artifact = {
    id: `art_${'a'.repeat(64)}`,
    agent_id: 'agt_1',
    name: 'report.txt',
    media_type: 'text/plain',
    sha256,
    size_bytes: bytes.length,
    created_at: '2026-09-16T00:00:00Z',
  };
  let committed: RequestInit | undefined;
  let exposeReceipt = false;
  const revisions: Uint8Array[] = [];
  h.post.mockImplementationOnce(async (init) => {
    committed = init;
    revisions.push(bytes);
    throw new TypeError('Connection dropped after durable admission');
  });
  const receipt = vi.fn(async (init?: RequestInit) => {
    if (!exposeReceipt || !committed) return json(null);
    expect(init?.body).toBe(committed.body);
    expect(new Headers(init?.headers).get('idempotency-key')).toBe(
      new Headers(committed.headers).get('idempotency-key'),
    );
    return json(status(1, 'completed'));
  });
  const request = h.fetch.getMockImplementation()!;
  const download = `/api/v1/agents/agt_1/artifacts/${artifact.id}`;
  h.fetch.mockImplementation(async (input, init) => {
    if (String(input) === '/api/v2/agents/agt_1/responses/receipt') return receipt(init);
    if (String(input) === download && revisions.length === 1) return json(artifact);
    if (String(input) === `${download}/download` && revisions.length === 1)
      return new Response(revisions[0]!.slice().buffer, {
        headers: { 'content-type': 'application/octet-stream' },
      });
    return request(input, init);
  });

  click();
  await screen.findByText('Awaiting confirmation', { selector: '.message__delivery' });
  expect(h.post).toHaveBeenCalledOnce();
  view.unmount();
  exposeReceipt = true;
  render(<Agent />);
  await waitFor(() => expect(receipt).toHaveBeenCalled());
  await waitFor(() =>
    expect(
      screen.queryByText('Awaiting confirmation', { selector: '.message__delivery' }),
    ).not.toBeInTheDocument(),
  );
  expect(screen.queryByRole('button', { name: 'Recover pending request' })).not.toBeInTheDocument();
  expect(h.post).toHaveBeenCalledOnce();
  expect(revisions).toHaveLength(1);
  const downloaded = await h.sdk.agents.downloadArtifact('agt_1', artifact.id);
  expect(Array.from(downloaded)).toEqual(Array.from(bytes));
});

it('uses observed receipt metadata only to reconcile replay while the acceptance identity check is still pending', async () => {
  const { h, field } = await setup();
  const response = deferred<Response>();
  h.post.mockReturnValueOnce(response.promise);
  click();
  await waitFor(() => expect(h.post).toHaveBeenCalledOnce());
  const identity = deferred<string>();
  h.currentUser.mockReturnValueOnce(identity.promise);
  await act(async () => response.resolve(accepted()));
  expect(screen.getByText('Sending…', { selector: '.message__delivery' })).toBeInTheDocument();
  expect(screen.queryByText('Sent', { selector: '.message__delivery' })).not.toBeInTheDocument();
  expect(field).toHaveValue('');
  await act(async () => {
    h.durable(1, { type: 'turn_started', turn_sequence: 1 }, binding);
    h.durable(2, { type: 'message', role: 'user', content: 'Immediate local message' });
    h.durable(3, { type: 'turn_completed', turn_sequence: 1 });
  });
  expect(bubbles('Immediate local message')).toHaveLength(1);
  expect(field).toHaveValue('');
  await act(async () => identity.resolve('alice'));
  await waitFor(() => expect(field).toHaveValue(''));
  expect(bubbles('Immediate local message')).toHaveLength(1);
});

it('retains two separately accepted identical messages until their own command appears', async () => {
  const { h, field, view, Agent } = await setup();
  click();
  await waitFor(() => expect(field).toHaveValue(''));
  fireEvent.change(field, { target: { value: 'Immediate local message' } });
  h.post.mockResolvedValueOnce(
    new Response(new ReadableStream(), {
      headers: {
        'content-type': 'text/event-stream',
        'x-cma-response-id': 'resp_2',
        'x-cma-command-id': 'cmd_2',
      },
    }),
  );
  click();
  await waitFor(() => expect(field).toHaveValue(''));
  expect(bubbles('Immediate local message')).toHaveLength(2);
  await act(async () => {
    h.durable(1, { type: 'turn_started', turn_sequence: 1 }, binding);
    h.durable(2, { type: 'message', role: 'user', content: 'Immediate local message' });
    h.durable(3, { type: 'turn_completed', turn_sequence: 1 });
  });
  expect(bubbles('Immediate local message')).toHaveLength(2);
  expect(screen.getAllByText('Sent', { selector: '.message__delivery' })).toHaveLength(1);
  h.snapshot.mockImplementation(async () =>
    json(
      page(
        [
          item(1, { type: 'turn_started', turn_sequence: 1 }, binding),
          item(2, { type: 'message', role: 'user', content: 'Immediate local message' }),
          item(3, { type: 'turn_completed', turn_sequence: 1 }),
        ],
        3,
      ),
    ),
  );
  view.unmount();
  const readsBeforeReopen = h.fetch.mock.calls.filter(([url]) =>
    String(url).endsWith('/commands/cmd_2'),
  ).length;
  const fetch = h.fetch.getMockImplementation()!;
  h.fetch.mockImplementation((input, init) =>
    String(input).endsWith('/commands/cmd_2')
      ? Promise.resolve(unavailable(503))
      : fetch(input, init),
  );
  render(<Agent />);
  await waitFor(() =>
    expect(
      h.fetch.mock.calls.filter(([url]) => String(url).endsWith('/commands/cmd_2')),
    ).toHaveLength(readsBeforeReopen + 1),
  );
  const notice = within(await screen.findByRole('region', { name: 'Message status' }));
  expect(notice.getByText('Message status could not be confirmed. Refresh status.')).toBeVisible();
  expect(notice.getAllByText('Immediate local message', { exact: true })).toHaveLength(1);
  expect(notice.getByRole('button', { name: 'Refresh status' })).toBeEnabled();
  expect(bubbles('Immediate local message')).toHaveLength(2);
  expect(h.post).toHaveBeenCalledTimes(2);
  const next = deferred<Response>();
  h.post.mockReturnValueOnce(next.promise);
  fireEvent.change(await screen.findByRole('textbox', { name: 'Message' }), {
    target: { value: 'After reload' },
  });
  await waitFor(() => expect(screen.getByRole('button', { name: 'Send message' })).toBeEnabled());
  click();
  expect(bubbles('Immediate local message')).toHaveLength(2);
  expect(bubbles('After reload')).toHaveLength(1);
});

it('keeps correlation after a transient post-receipt identity failure without claiming acceptance or duplicating replay', async () => {
  const { h, field } = await setup();
  const response = deferred<Response>();
  h.post.mockReturnValueOnce(response.promise);
  click();
  await waitFor(() => expect(h.post).toHaveBeenCalledOnce());
  const identity = deferred<string>();
  h.currentUser.mockReturnValueOnce(identity.promise);
  await act(async () => response.resolve(accepted()));
  await act(async () => {
    h.durable(1, { type: 'turn_started', turn_sequence: 1 }, binding);
    h.durable(2, { type: 'message', role: 'user', content: 'Immediate local message' });
    identity.reject(new Error('Identity temporarily unavailable'));
  });
  expect(bubbles('Immediate local message')).toHaveLength(1);
  expect(field).toHaveValue('Immediate local message');
  expect(screen.queryByText('Sent', { selector: '.message__delivery' })).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Recover pending request' })).toBeEnabled();
  expect(h.post).toHaveBeenCalledOnce();
});

it('hides a pending preview on account change without releasing the identity-gated send', async () => {
  const { h, field, view, Agent } = await setup();
  const identity = deferred<string>();
  const checks = h.currentUser.mock.calls.length;
  h.currentUser.mockReturnValueOnce(identity.promise);
  click();
  expect(bubbles('Immediate local message')).toHaveLength(1);
  // The message waits for its own check. Later checks find the new account.
  await waitFor(() => expect(h.currentUser.mock.calls.length).toBeGreaterThan(checks));
  h.currentUser.mockResolvedValue('bob');
  view.rerender(<Agent viewer="bob" />);
  expect(
    screen.queryByText('Sending…', { selector: '.message__delivery' }),
  ).not.toBeInTheDocument();
  expect(screen.queryAllByRole('article', { name: 'You' })).toHaveLength(0);
  await act(async () => identity.resolve('alice'));
  expect(h.post).not.toHaveBeenCalled();
  expect(field).not.toBeInTheDocument();
  expect(await screen.findByRole('textbox', { name: 'Message' })).toHaveValue('');
});
