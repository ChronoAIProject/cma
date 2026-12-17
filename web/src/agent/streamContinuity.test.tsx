import { act, render, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { MessageStream } from './MessageStream';
import { conversationFromTranscript } from './conversation';
import { mergeTranscriptSnapshot } from './chronology';
import { foldV2Frame, foldV2Item } from './transport/projection';
import type { ConversationState } from './model';
import type { AnswerDeliverable, V2AgentStreamFrame } from '@cma/client';

const agent = 'agt_stream';
const incarnation = 'a'.repeat(64);
const at = '2026-11-06T00:00:00Z';

function state(): ConversationState {
  return {
    ...conversationFromTranscript({ agentId: agent, throughSeq: 0, turns: [] }),
    agentIncarnation: incarnation,
    agentCursor: 'cursor:0',
  };
}

function durable(
  sequence: number,
  kind: unknown,
): Extract<V2AgentStreamFrame, { type: 'cma.agent.event' }> {
  return {
    type: 'cma.agent.event' as const,
    data: {
      agent_id: agent,
      incarnation,
      cursor: `cursor:${sequence}`,
      sequence,
      appended_at: at,
      kind,
      response_binding: null,
    },
  } as Extract<V2AgentStreamFrame, { type: 'cma.agent.event' }>;
}

function live(
  delta: string,
  messageId = 'live-answer',
): Extract<V2AgentStreamFrame, { type: 'cma.agent.live' }> {
  return {
    type: 'cma.agent.live' as const,
    data: {
      agent_id: agent,
      incarnation,
      turn_sequence: 1,
      after_sequence: 1,
      message_id: messageId,
      kind: 'text_delta' as const,
      delta,
    },
  };
}

function gap(
  reason: 'lagged' | 'reconnected' = 'lagged',
): Extract<V2AgentStreamFrame, { type: 'cma.agent.live_gap' }> {
  return {
    type: 'cma.agent.live_gap' as const,
    data: {
      agent_id: agent,
      incarnation,
      turn_sequence: 1,
      frames: reason === 'lagged' ? 1 : null,
      reason,
    },
  };
}

const partialReply = 'Partial reply · The beginning may be missing.';
const waiting = 'Live reply may be incomplete. Waiting for recorded output.';

function reopenedReply(suffix: string, prompt?: string) {
  let current = foldV2Item(state(), durable(1, { type: 'turn_started', turn_sequence: 1 }).data);
  if (prompt !== undefined)
    current = foldV2Item(
      current,
      durable(2, { type: 'message', role: 'user', content: prompt }).data,
    );
  const fragment = live(suffix);
  return foldV2Frame(
    foldV2Frame(current, gap('reconnected'), agent),
    { ...fragment, data: { ...fragment.data, after_sequence: current.cursor } },
    agent,
  );
}

it('withholds the received suffix until the recorded reply restores Markdown', () => {
  const suffix = '    9. const λ = "你好";\n```\n[plain](https://example.test)';
  const code = '    8. const α = "start";\n    9. const λ = "你好";\n';
  let current = reopenedReply(suffix);
  const view = render(<MessageStream conversation={current} onApproval={vi.fn()} />);
  expect(view.queryByRole('article', { name: 'Chrono Agent' })).toBeNull();
  expect(view.container).not.toHaveTextContent('const λ');
  expect(view.queryByText(partialReply)).toBeNull();
  expect(view.queryByText(waiting)).toBeNull();

  current = foldV2Item(
    current,
    durable(2, {
      type: 'message',
      role: 'assistant',
      content: `\`\`\`text\n${code}\`\`\`\n\n8. Done`,
    }).data,
  );
  current = foldV2Item(current, durable(3, { type: 'turn_completed', turn_sequence: 1 }).data);
  view.rerender(<MessageStream conversation={current} onApproval={vi.fn()} />);
  const row = view.getByRole('article', { name: 'Chrono Agent' });
  expect(row.querySelector('pre code')?.textContent).toBe(code);
  expect(row.querySelector('ol')).toHaveAttribute('start', '8');
  expect(row.querySelector('[data-streaming-caret]')).toBeNull();
  expect(view.queryByText(/Partial reply/)).toBeNull();
  expect(view.queryByText(waiting)).toBeNull();
});

const recordedFile: AnswerDeliverable = {
  id: `delivery_${'b'.repeat(64)}`,
  reference: {
    agent_id: agent,
    resource: { kind: 'live_file', path: 'checklist.txt' },
    name: 'checklist.txt',
    media_type: 'text/plain',
    size_bytes: 3,
    sha256: 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',
  },
  status: 'unchecked',
};
const encodedFile = btoa(JSON.stringify(recordedFile.reference))
  .replaceAll('+', '-')
  .replaceAll('/', '_')
  .replaceAll('=', '');
const deliveryMarker = `<!--cma-deliverable:v1:${encodedFile}-->`;

it.each([
  ['complete marker', deliveryMarker],
  ['encoded suffix without delimiters', encodedFile.slice(12, 56)],
])('withholds a %s until recorded replay restores the file card', async (_kind, fragment) => {
  let current = reopenedReply(`${fragment}\nAn unverified caption`);
  const answerDeliverables = vi.fn().mockResolvedValue({
    agent_id: agent,
    answer_id: 'event:2',
    turn_sequence: 1,
    items: [recordedFile],
  });
  const deliverables = {
    agentId: agent,
    viewerId: 'fixture-viewer',
    client: {
      answerDeliverables,
      readAnswerDeliverable: vi.fn(),
      downloadAnswerDeliverable: vi.fn(),
    },
  };
  const stream = () => (
    <MessageStream conversation={current} onApproval={vi.fn()} deliverables={deliverables} />
  );
  const view = render(stream());
  expect(view.queryByRole('article', { name: 'Chrono Agent' })).toBeNull();
  expect(view.container).not.toHaveTextContent(fragment);
  expect(view.container).not.toHaveTextContent('An unverified caption');
  expect(view.queryByText(partialReply)).toBeNull();
  expect(view.queryByText(waiting)).toBeNull();
  expect(answerDeliverables).not.toHaveBeenCalled();
  expect(view.queryByRole('list', { name: 'Answer deliverables' })).toBeNull();

  const snapshot = foldV2Item(state(), durable(1, { type: 'turn_started', turn_sequence: 1 }).data);
  const withAnswer = foldV2Item(
    snapshot,
    durable(2, {
      type: 'message',
      role: 'assistant',
      content: `The checklist is ready.\n${deliveryMarker}`,
    }).data,
  );
  current = mergeTranscriptSnapshot(
    current,
    foldV2Item(withAnswer, durable(3, { type: 'turn_completed', turn_sequence: 1 }).data),
  );
  view.rerender(stream());
  const row = view.getByRole('article', { name: 'Chrono Agent' });
  expect(within(row).getByText('The checklist is ready.')).toBeVisible();
  expect(await within(row).findByRole('button', { name: 'Download checklist.txt' })).toBeVisible();
  expect(row).not.toHaveTextContent(encodedFile);
  expect(view.queryByText(partialReply)).toBeNull();
  expect(view.queryByText(waiting)).toBeNull();
});

it.each(['turn_failed', 'turn_cancelled', 'turn_completed'] as const)(
  'keeps the suffix hidden and stops waiting after %s without recorded output',
  (type) => {
    const prompt = 'Make a short checklist.';
    let current = reopenedReply(encodedFile.slice(12, 56), prompt);
    const view = render(<MessageStream conversation={current} onApproval={vi.fn()} />);
    expect(view.queryByText(partialReply)).toBeNull();
    current = foldV2Frame(current, gap(), agent);
    view.rerender(<MessageStream conversation={current} onApproval={vi.fn()} />);
    expect(view.getByText(waiting)).toBeVisible();

    const terminal =
      type === 'turn_failed'
        ? { type, turn_sequence: 1, failure: { class: 'runtime', detail: 'Synthetic failure' } }
        : { type, turn_sequence: 1 };
    current = foldV2Item(current, durable(3, terminal).data);
    view.rerender(<MessageStream conversation={current} onApproval={vi.fn()} />);
    expect(view.container).not.toHaveTextContent(encodedFile.slice(12, 56));
    expect(view.queryByText(partialReply)).toBeNull();
    expect(view.queryByText(waiting)).toBeNull();
    const notice = view.getByText('Reply incomplete');
    expect(notice).toBeVisible();
    expect(view.getByText(prompt).compareDocumentPosition(notice)).toBe(
      Node.DOCUMENT_POSITION_FOLLOWING,
    );
    expect(notice).toHaveTextContent(/^Reply incomplete$/);
  },
);

it('keeps a new turn fully formatted after a previous turn was observed mid-stream', () => {
  let current = foldV2Item(state(), durable(1, { type: 'turn_started', turn_sequence: 1 }).data);
  const reconnect = gap();
  current = foldV2Frame(
    current,
    { ...reconnect, data: { ...reconnect.data, reason: 'reconnected', frames: null } },
    agent,
  );
  current = foldV2Item(current, durable(2, { type: 'turn_cancelled', turn_sequence: 1 }).data);
  current = foldV2Item(current, durable(3, { type: 'turn_started', turn_sequence: 3 }).data);
  const next = live('```text\nContiguous reply\n```');
  current = foldV2Frame(
    current,
    { ...next, data: { ...next.data, turn_sequence: 3, after_sequence: 3 } },
    agent,
  );
  const view = render(<MessageStream conversation={current} onApproval={vi.fn()} />);
  expect(view.queryByText(/Partial reply/)).toBeNull();
  expect(view.container.querySelector('pre code')).toHaveTextContent('Contiguous reply');
});

it('keeps visible streaming text monotonic and ignores every post-gap fragment', () => {
  let current = foldV2Item(state(), durable(1, { type: 'turn_started', turn_sequence: 1 }).data);
  const lengths: number[] = [];
  current = foldV2Frame(current, live('first'), agent);
  lengths.push(current.messages[0]?.content.length ?? 0);
  current = foldV2Frame(current, gap(), agent);
  lengths.push(current.messages[0]?.content.length ?? 0);
  current = foldV2Frame(current, live('hole'), agent);
  lengths.push(current.messages[0]?.content.length ?? 0);
  current = foldV2Frame(current, gap(), agent);
  lengths.push(current.messages[0]?.content.length ?? 0);
  expect(lengths).toEqual([5, 5, 5, 5]);
  expect(current.messages[0]?.content).toBe('first');
  expect(current.messages[0]?.content).not.toBe('');
});

it.each(['replay', 'snapshot'])(
  'warns when a reconnect discards reply text, then clears on the recorded reply by %s',
  (observation) => {
    const started = foldV2Item(
      state(),
      durable(1, { type: 'turn_started', turn_sequence: 1 }).data,
    );
    const prefix = foldV2Frame(started, live('Visible beginning'), agent);
    let current = foldV2Frame(prefix, gap('reconnected'), agent);
    const draw = () => <MessageStream conversation={current} onApproval={vi.fn()} />;
    const view = render(draw());
    const slot = view.container.querySelector('.message-stream__live-recovery-slot');
    expect(slot).toBeEmptyDOMElement();
    current = foldV2Frame(current, live(''), agent);
    view.rerender(draw());
    expect(slot).toBeEmptyDOMElement();

    for (const chunk of ['first dropped chunk', 'second dropped chunk']) {
      current = foldV2Frame(current, live(chunk), agent);
      view.rerender(draw());
      expect(within(slot as HTMLElement).getAllByText(waiting)).toHaveLength(1);
      expect(view.getByText('Visible beginning')).toBeVisible();
      expect(view.queryByText(chunk)).toBeNull();
    }

    const reply = durable(2, { type: 'message', role: 'assistant', content: 'The recorded reply' });
    current =
      observation === 'replay'
        ? foldV2Item(current, reply.data)
        : mergeTranscriptSnapshot(current, foldV2Item(started, reply.data));
    view.rerender(draw());
    expect(view.getByText('The recorded reply')).toBeVisible();
    expect(slot).toBeEmptyDOMElement();
    expect(view.queryByText('Reply incomplete')).toBeNull();
  },
);

it.each(['replay', 'snapshot'])(
  'keeps a terminal notice for a discarded reply without a visible prefix on %s',
  (observation) => {
    const started = foldV2Item(
      state(),
      durable(1, { type: 'turn_started', turn_sequence: 1 }).data,
    );
    const prompt = 'Review the checklist.';
    const withPrompt = foldV2Item(
      started,
      durable(2, { type: 'message', role: 'user', content: prompt }).data,
    );
    const thought = live('Checking the file', 'thought');
    const reasoning = foldV2Frame(
      withPrompt,
      { ...thought, data: { ...thought.data, kind: 'reasoning_summary_delta', after_sequence: 2 } },
      agent,
    );
    const suffix = live('Discarded reply text');
    const interrupted = foldV2Frame(
      foldV2Frame(reasoning, gap('reconnected'), agent),
      { ...suffix, data: { ...suffix.data, after_sequence: 2 } },
      agent,
    );
    const terminal = durable(3, { type: 'turn_cancelled', turn_sequence: 1 }).data;
    const ended =
      observation === 'replay'
        ? foldV2Item(interrupted, terminal)
        : mergeTranscriptSnapshot(interrupted, foldV2Item(withPrompt, terminal));
    const view = render(<MessageStream conversation={ended} onApproval={vi.fn()} />);
    expect(view.queryByRole('article', { name: 'Chrono Agent' })).toBeNull();
    expect(view.queryByText(waiting)).toBeNull();
    const notice = view.getByText('Reply incomplete');
    expect(notice).toBeVisible();
    expect(view.getByText(prompt).compareDocumentPosition(notice)).toBe(
      Node.DOCUMENT_POSITION_FOLLOWING,
    );
  },
);

it.each(['lagged', 'reconnected'] as const)(
  'settles a %s reply on durable replacement while the turn is active',
  (reason) => {
    const initial = state();
    let current = foldV2Frame(
      foldV2Item(initial, durable(1, { type: 'turn_started', turn_sequence: 1 }).data),
      live('partial'),
      agent,
    );
    const view = render(<MessageStream conversation={current} onApproval={vi.fn()} />);
    const row = view.getByRole('article', { name: 'Chrono Agent' });
    current = foldV2Frame(current, gap(reason), agent);
    current = foldV2Item(
      current,
      durable(2, { type: 'status_changed', from: 'ready', to: 'working' }).data,
    );
    const suffix = live('suffix-with-a-hole');
    current = foldV2Frame(
      current,
      { ...suffix, data: { ...suffix.data, after_sequence: 2 } },
      agent,
    );
    view.rerender(<MessageStream conversation={current} onApproval={vi.fn()} />);
    expect(current.liveGapRuns).toEqual(new Set(['1']));
    expect(view.getByRole('article', { name: 'Chrono Agent' })).toBe(row);
    expect(row.querySelector('.agent-content')?.textContent).toBe('partial');
    const slot = view.container.querySelector('.message-stream__live-recovery-slot');
    expect(slot).toHaveTextContent(waiting);
    current = foldV2Item(
      current,
      durable(3, { type: 'message', role: 'assistant', content: 'Authoritative recorded answer' })
        .data,
    );
    current = foldV2Frame(
      current,
      { ...suffix, data: { ...suffix.data, after_sequence: 2 } },
      agent,
    );
    view.rerender(<MessageStream conversation={current} onApproval={vi.fn()} />);
    expect(current.activeRunId).toBe('1');
    expect(current.turnOutcomes?.['1']).toBeUndefined();
    expect(current.liveGapRuns?.has('1')).not.toBe(true);
    expect(current.messages).toHaveLength(1);
    expect(current.messages.some((message) => message.liveOnly)).toBe(false);
    expect(view.getByRole('article', { name: 'Chrono Agent' })).toBe(row);
    expect(row).toHaveTextContent('Authoritative recorded answer');
    expect(
      view.container.querySelector('.message-stream__live-recovery-slot'),
    ).toBeEmptyDOMElement();
    const next = live('Next live reply', 'live-next');
    current = foldV2Frame(current, { ...next, data: { ...next.data, after_sequence: 3 } }, agent);
    view.rerender(<MessageStream conversation={current} onApproval={vi.fn()} />);
    expect(view.getAllByRole('article', { name: 'Chrono Agent' })[0]).toBe(row);
    expect(view.getByText('Next live reply')).toBeVisible();
  },
);

it('keeps multiple assistant messages unique and stable across durable replacement', () => {
  let current = foldV2Item(state(), durable(1, { type: 'turn_started', turn_sequence: 1 }).data);
  current = foldV2Frame(current, live('first', 'live-first'), agent);
  current = foldV2Frame(current, live('second', 'live-second'), agent);
  current = foldV2Item(
    current,
    durable(2, {
      type: 'tool_started',
      call_id: 'tool',
      title: 'Inspect',
      kind: 'read',
      status: 'running',
    }).data,
  );
  const errors = vi.spyOn(console, 'error').mockImplementation(() => {});
  const view = render(<MessageStream conversation={current} onApproval={vi.fn()} />);
  const before = [...view.container.querySelectorAll<HTMLElement>('[data-message-key]')];
  current = foldV2Item(
    current,
    durable(3, { type: 'message', role: 'assistant', content: 'first durable' }).data,
  );
  current = foldV2Item(
    current,
    durable(4, { type: 'message', role: 'assistant', content: 'second durable' }).data,
  );
  act(() => view.rerender(<MessageStream conversation={current} onApproval={vi.fn()} />));
  const after = [...view.container.querySelectorAll<HTMLElement>('[data-message-key]')];
  expect(after).toHaveLength(2);
  expect(after[0]).toBe(before[0]);
  expect(after[1]).toBe(before[1]);
  expect(
    [...view.container.querySelectorAll('.agent-content')].map((node) => node.textContent),
  ).toEqual(['first durable', 'second durable']);
  expect(errors.mock.calls.some(([message]) => String(message).includes('unique "key"'))).toBe(
    false,
  );
  errors.mockRestore();
});

it('clears the fixed live recovery slot when durable completion is recorded', () => {
  let current = foldV2Frame(
    foldV2Item(state(), durable(1, { type: 'turn_started', turn_sequence: 1 }).data),
    live('partial'),
    agent,
  );
  current = foldV2Frame(current, gap(), agent);
  const view = render(<MessageStream conversation={current} onApproval={vi.fn()} />);
  expect(view.container.querySelector('.message-stream__live-recovery-slot')).toHaveTextContent(
    'Live reply may be incomplete. Waiting for recorded output.',
  );
  current = foldV2Item(
    current,
    durable(2, { type: 'message', role: 'assistant', content: 'complete answer' }).data,
  );
  current = foldV2Item(current, durable(3, { type: 'turn_completed', turn_sequence: 1 }).data);
  act(() => view.rerender(<MessageStream conversation={current} onApproval={vi.fn()} />));
  expect(view.container.querySelector('.message-stream__live-recovery-slot')).toBeEmptyDOMElement();
  expect(view.container.querySelector('.active-thinking[data-presence="visible"]')).toBeNull();
  expect(view.container.querySelector('[data-streaming]')).toBeNull();
});

it('does not unfreeze the second message when a snapshot contains the first message', () => {
  let current = foldV2Item(state(), durable(1, { type: 'turn_started', turn_sequence: 1 }).data);
  current = foldV2Item(
    current,
    durable(2, { type: 'message', role: 'assistant', content: 'first durable' }).data,
  );
  const second = live('second partial', 'live-second');
  current = foldV2Frame(current, { ...second, data: { ...second.data, after_sequence: 2 } }, agent);
  current = foldV2Frame(current, gap(), agent);
  let snapshot = foldV2Item(state(), durable(1, { type: 'turn_started', turn_sequence: 1 }).data);
  snapshot = foldV2Item(
    snapshot,
    durable(2, { type: 'message', role: 'assistant', content: 'first durable' }).data,
  );
  const stale = snapshot;
  snapshot = foldV2Item(
    snapshot,
    durable(3, { type: 'status_changed', from: 'ready', to: 'working' }).data,
  );
  const before = current.messages[1];
  let merged = mergeTranscriptSnapshot(current, snapshot);
  merged = mergeTranscriptSnapshot(merged, snapshot);
  merged = mergeTranscriptSnapshot(merged, stale);
  expect(merged.cursor).toBe(3);
  expect(merged.activeRunId).toBe('1');
  expect(merged.turnOutcomes?.['1']).toBeUndefined();
  expect(merged.messages[1]).toMatchObject({ id: before?.id, renderKey: before?.renderKey });
  expect(merged.messages.map((message) => message.content)).toEqual([
    'first durable',
    'second partial',
  ]);
  expect(merged.liveGapRuns?.has('1')).toBe(true);
  expect(merged.recovery.filter((notice) => notice.clearsOn !== undefined)).toEqual([
    expect.objectContaining({
      runId: '1',
      title: 'Live reply may be incomplete. Waiting for recorded output.',
    }),
  ]);
});

it('keeps the same reply DOM node through snapshot replacement and repeated snapshots', () => {
  let current = foldV2Item(state(), durable(1, { type: 'turn_started', turn_sequence: 1 }).data);
  current = foldV2Frame(current, live('partial'), agent);
  const view = render(<MessageStream conversation={current} onApproval={vi.fn()} />);
  const node = view.container.querySelector('[data-message-key]');
  expect(node).not.toBeNull();
  let snapshot = foldV2Item(state(), durable(1, { type: 'turn_started', turn_sequence: 1 }).data);
  snapshot = foldV2Item(
    snapshot,
    durable(2, { type: 'message', role: 'assistant', content: 'partial completed' }).data,
  );
  for (let pass = 0; pass < 2; pass += 1) {
    current = mergeTranscriptSnapshot(current, snapshot);
    view.rerender(<MessageStream conversation={current} onApproval={vi.fn()} />);
    expect(view.container.querySelector('[data-message-key]')).toBe(node);
    expect(node).toHaveTextContent('partial completed');
  }
});

it('replaces a frozen second reply with authoritative snapshot text even when its prefix differs', () => {
  let snapshot = foldV2Item(state(), durable(1, { type: 'turn_started', turn_sequence: 1 }).data);
  snapshot = foldV2Item(
    snapshot,
    durable(2, { type: 'message', role: 'assistant', content: 'first durable' }).data,
  );
  const second = live('second partial', 'live-second');
  let current = foldV2Frame(
    snapshot,
    { ...second, data: { ...second.data, after_sequence: 2 } },
    agent,
  );
  current = foldV2Frame(current, gap(), agent);
  const view = render(<MessageStream conversation={current} onApproval={vi.fn()} />);
  const nodes = [...view.container.querySelectorAll('[data-message-key]')];
  expect(nodes).toHaveLength(2);
  current = mergeTranscriptSnapshot(current, snapshot);
  expect(current.liveGapRuns?.has('1')).toBe(true);
  snapshot = foldV2Item(
    snapshot,
    durable(3, { type: 'message', role: 'assistant', content: 'authoritative second answer' }).data,
  );
  for (let pass = 0; pass < 2; pass += 1) {
    current = mergeTranscriptSnapshot(current, snapshot);
    view.rerender(<MessageStream conversation={current} onApproval={vi.fn()} />);
    const replies = [...view.container.querySelectorAll('[data-message-key]')];
    expect(replies).toHaveLength(2);
    expect(replies[0]).toBe(nodes[0]);
    expect(replies[1]).toBe(nodes[1]);
    expect(replies[1]).toHaveTextContent('authoritative second answer');
    expect(current.activeRunId).toBe('1');
    expect(current.turnOutcomes?.['1']).toBeUndefined();
    expect(current.messages.some((message) => message.liveOnly)).toBe(false);
    expect(current.liveGapRuns?.has('1')).not.toBe(true);
    expect(
      view.container.querySelector('.message-stream__live-recovery-slot'),
    ).toBeEmptyDOMElement();
  }
});
