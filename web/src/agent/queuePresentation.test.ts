import { expect, it, vi } from 'vitest';
import type { ConversationState } from './model';
import type { OptimisticMessage } from './optimisticMessages';
import type { QueuedInputsControl } from './transport/queuedInputsStatus';
import { queuePresentation } from './queuePresentation';
import { createStreamTimeline } from './streamTimeline';

const conversation: ConversationState = {
  messages: [],
  toolCalls: [],
  reasoning: [],
  approvals: [],
  plans: [],
  recovery: [],
  cursor: 0,
};
const active = (commandId: string): ConversationState => ({
  ...conversation,
  activeRunId: '1',
  responseBinding: { commandId, responseId: `resp_${commandId}`, turnSequence: 1 },
});
const row = (commandId: string) => ({
  commandId,
  responseId: `resp_${commandId}`,
  revision: 7,
  input: `Message ${commandId} /home/attachments/${commandId}.png`,
});
const queue = (ids: string[]): QueuedInputsControl => ({
  items: ids.map(row),
  outcomes: [],
  managedCommandIds: new Set(ids),
  edit: vi.fn(),
  remove: vi.fn(),
  recover: vi.fn(),
  refresh: vi.fn(),
});
const message = (id: string, queued?: boolean): OptimisticMessage => ({
  id,
  content: row(id).input,
  queued,
  state: 'accepted',
  receipt: { commandId: id, responseId: row(id).responseId },
});

it('keeps real queue entries across idle handoff and displays the starting entry once with its attachments', () => {
  const control = queue(['b', 'c']);
  const input = [message('b', true), message('c', true)];
  for (const state of [active('a'), conversation]) {
    const result = queuePresentation(state, input, control);
    expect(result.items).toEqual(control.items);
    expect(result.messages).toEqual([]);
  }
  const starting = queuePresentation(active('b'), input, control);
  expect(starting.items).toEqual([row('c')]);
  expect(starting.messages).toEqual([message('b', false)]);
  const delivered = queuePresentation(
    {
      ...active('b'),
      messages: [
        {
          id: 'event:2',
          role: 'user',
          content: row('b').input,
          status: 'complete',
          commandId: 'b',
        },
      ],
    },
    [],
    control,
  );
  expect(delivered.items).toEqual([row('c')]);
  expect(delivered.messages).toEqual([]);
});

it('preserves recovered queue entries and bridges their own start before the durable user frame', () => {
  const control = queue(['b', 'c']);
  expect(queuePresentation(conversation, [message('c')], control).items).toEqual(control.items);
  const started = queuePresentation(active('b'), [], control);
  expect(started.items).toEqual([row('c')]);
  expect(started.messages).toHaveLength(1);
  expect(started.messages[0]).toMatchObject({
    content: row('b').input,
    queued: false,
    receipt: { commandId: 'b', responseId: 'resp_b' },
  });
});

it('suppresses the delivered identity while keeping a distinct queue row with the same text', () => {
  const delivered = row('delivered');
  const waiting = { ...row('waiting'), input: delivered.input };
  const state: ConversationState = {
    ...conversation,
    messages: [
      {
        id: 'event:2',
        role: 'user',
        content: delivered.input,
        status: 'complete',
        commandId: delivered.commandId,
        responseId: delivered.responseId,
      },
    ],
  };
  expect(queuePresentation(state, [], { ...queue([]), items: [delivered, waiting] }).items).toEqual(
    [waiting],
  );
});

it('places only the exact started input above its reply when queued inputs have identical text', () => {
  const { project } = createStreamTimeline();
  const same = 'Review the notes';
  const control = {
    ...queue(['a', 'b']),
    items: ['a', 'b'].map((id) => ({ ...row(id), input: same })),
  };
  const state: ConversationState = {
    ...active('a'),
    messages: [
      { id: 'reply', role: 'assistant', runId: '1', content: 'Reply', status: 'complete' },
    ],
  };
  const sender = queuePresentation(
    state,
    ['a', 'b'].map((id) => ({
      ...message(id, true),
      content: same,
    })),
    control,
  );
  const otherTab = queuePresentation(state, [], control);
  for (const visible of [sender, otherTab]) {
    expect(visible.items.map(({ commandId }) => commandId)).toEqual(['b']);
    expect(project(state, false, visible.messages).items).toMatchObject([
      { kind: 'optimistic', item: { receipt: { commandId: 'a' } } },
      { kind: 'message', item: { id: 'reply' } },
    ]);
  }
});

it('retains admitted input when discovery omits it without outcome evidence', () => {
  const control = queue(['b']);
  expect(
    queuePresentation(conversation, [message('b', true)], { ...control, items: [] }).messages,
  ).toEqual([message('b', true)]);
});

it('shows the confirmed edit in the matching optimistic message after a stale queue read', () => {
  const next = message('b', true);
  const outcomes = [
    { ...row('b'), input: 'Saved edit', kind: 'waiting' as const, terminal: false },
  ];
  const confirmedEdits = new Map([
    ['b', { commandId: 'b', responseId: 'resp_b', revision: 8, text: 'Saved edit' }],
  ]);
  const control = { ...queue(['c']), outcomes, confirmedEdits };
  const result = queuePresentation(active('b'), [next], control);
  expect(result).toEqual({
    items: control.items,
    outcomes: [],
    messages: [{ ...next, content: 'Saved edit', queued: false }],
  });

  const otherResponse = {
    ...next,
    receipt: { commandId: 'b', responseId: 'resp_other' },
  };
  expect(queuePresentation(active('b'), [otherResponse], control).messages).toEqual([
    otherResponse,
  ]);
});

it.each([false, undefined])(
  'keeps an acknowledged interrupt in the transcript during handoff (queued=%s)',
  (queued) => {
    const next = { ...message('b', queued), source: 'interrupt' as const };
    const other = { ...row('c'), input: next.content };
    const control = { ...queue(['b', 'c']), items: [row('b'), other] };
    for (const state of [active('a'), conversation, active('b')]) {
      const result = queuePresentation(state, [next], control);
      expect(result.items).toEqual([other]);
      expect(result.messages).toEqual([
        expect.objectContaining({ id: 'b', content: next.content }),
      ]);
    }
  },
);

it('keeps an interrupt visible if queue discovery beats its receipt', () => {
  const next: OptimisticMessage = {
    id: 'local',
    state: 'sending',
    content: row('b').input,
    source: 'interrupt',
    queued: false,
    queueBeforeSend: ['older'],
  };
  const control = queue(['older', 'b']);
  for (const state of [active('a'), active('b')]) {
    const result = queuePresentation(state, [next], control);
    expect(result.items).toEqual([row('older')]);
    expect(result.messages).toEqual([next]);
  }
  const uncertain = { ...next, state: 'unconfirmed' as const };
  expect(queuePresentation(active('a'), [uncertain], control).items).toEqual(control.items);
});

it('keeps status refresh available when a queued message disappears and its read fails', () => {
  const outcomes = [{ ...row('b'), kind: 'unknown' as const, terminal: false }];
  const result = queuePresentation(active('a'), [message('b', true)], { ...queue([]), outcomes });
  expect(result.outcomes).toEqual(outcomes);
  expect(result.messages).toEqual([]);
});

it.each(['unknown', 'waiting', 'starting', 'running', 'completed'] as const)(
  'preserves an accepted queue entry when %s cannot replace its original text',
  (kind) => {
    const next = message('b', true);
    const result = queuePresentation(active('a'), [next], {
      ...queue([]),
      outcomes: [
        {
          ...row('b'),
          input: kind === 'unknown' ? undefined : next.content,
          kind,
          terminal: kind === 'completed',
        },
      ],
    });
    expect(result.messages).toEqual([next]);
    expect(result.outcomes).toEqual([]);
  },
);

it.each(['unknown', 'waiting', 'starting', 'running', 'completed'] as const)(
  'keeps an accepted message while its command is %s and the durable frame has not arrived',
  (kind) => {
    const next = { ...message('b'), source: 'interrupt' as const };
    const result = queuePresentation(active('a'), [next], {
      ...queue([]),
      outcomes: [{ ...row('b'), kind, terminal: kind === 'completed' }],
    });
    expect(result.messages).toEqual([next]);
    expect(result.outcomes).toEqual([]);
  },
);

it.each(['review', 'uncertain', 'failed'] as const)(
  'shows a %s outcome for an accepted interruption that needs attention',
  (kind) => {
    const next = { ...message('b'), source: 'interrupt' as const };
    const outcomes = [{ ...row('b'), kind, terminal: kind === 'failed' }];
    const result = queuePresentation(active('a'), [next], { ...queue([]), outcomes });
    expect(result.messages).toEqual([]);
    expect(result.outcomes).toEqual(outcomes);
  },
);

it('does not hide uncertain queue mutations behind an active input', () => {
  const control = queue(['b']);
  const recovery = { ...control, items: [{ ...row('b'), needsRecovery: true }] };
  const result = queuePresentation(active('b'), [message('b', false)], recovery);
  expect(result.items).toEqual(recovery.items);
  expect(result.messages).toEqual([]);
});

it('does not use a previous turn binding to remove another queued entry', () => {
  const control = queue(['b']);
  const stale = { ...active('b'), activeRunId: '2' };
  expect(queuePresentation(stale, [], control).items).toEqual(control.items);
});

it.each(['exact', 'other response', 'other command'] as const)(
  'puts review inside the existing recovery row only for the exact pair (%s)',
  (match) => {
    const pending = { ...row('b'), needsRecovery: true, pendingEdit: 'Keep my edit' };
    const review = {
      ...row(match === 'other command' ? 'c' : 'b'),
      ...(match === 'other response' ? { responseId: 'resp_other' } : {}),
      kind: 'review' as const,
      terminal: false,
    };
    const result = queuePresentation(conversation, [], {
      ...queue([]),
      items: [pending],
      outcomes: [review],
    });
    expect(result.items).toEqual([match === 'exact' ? { ...pending, needsReview: true } : pending]);
    expect(result.outcomes).toEqual(match === 'exact' ? [] : [review]);
  },
);

it.each([
  { responseId: 'resp_b', liveOnly: false, recorded: true },
  { responseId: 'resp_other', liveOnly: false, recorded: false },
  { responseId: undefined, liveOnly: false, recorded: false },
  { responseId: 'resp_b', liveOnly: true, recorded: false },
])(
  'hides the recovery original only for a recorded matching response (%j)',
  ({ responseId, liveOnly, recorded }) => {
    const pending = { ...row('b'), needsRecovery: true, pendingEdit: 'Keep my edit' };
    const history: ConversationState = {
      ...conversation,
      messages: [
        {
          id: 'event:4',
          role: 'user',
          status: 'complete',
          commandId: pending.commandId,
          responseId,
          content: pending.input,
          liveOnly,
        },
      ],
    };
    const result = queuePresentation(history, [], {
      ...queue([]),
      items: [pending],
      outcomes: [{ ...row('b'), kind: 'review', terminal: false }],
    });
    expect(result.items).toEqual([
      {
        ...pending,
        needsReview: true,
        ...(recorded && { originalInHistory: true }),
      },
    ]);
  },
);

it('retains known queues and recovery while deferring new discovery until an idle Send settles', () => {
  const control = queue(['older', 'new']);
  const pending: OptimisticMessage = {
    id: 'local',
    content: 'Same text is not identity',
    state: 'sending',
    queued: false,
    queueBeforeSend: ['older'],
  };
  expect(queuePresentation(conversation, [pending], control).items).toEqual([row('older')]);
  expect(
    queuePresentation(conversation, [{ ...pending, state: 'unconfirmed' }], control).items,
  ).toEqual(control.items);
  const recovery = {
    ...control,
    items: [...control.items, { ...row('recovery'), needsRecovery: true }],
  };
  expect(
    queuePresentation(conversation, [pending], recovery).items.map((item) => item.commandId),
  ).toEqual(['older', 'recovery']);
});

it('preserves an unconfirmed input without synthesizing another bubble for its unknown command', () => {
  const pending: OptimisticMessage = {
    id: 'local',
    content: 'Unconfirmed input /home/attachments/local.png',
    state: 'unconfirmed',
    queued: false,
    queueBeforeSend: ['older'],
  };
  const control = queue(['older', 'new']);
  const ownStart = queuePresentation(active('new'), [pending], control);
  expect(ownStart.messages).toEqual([pending]);
  expect(ownStart.items).toEqual([row('older')]);

  // An already known queue entry has independent identity and remains visible.
  const previousStart = queuePresentation(active('older'), [pending], control);
  expect(previousStart.messages).toHaveLength(2);
  expect(previousStart.messages[0]).toEqual(pending);
  expect(previousStart.messages[1]).toMatchObject({
    content: row('older').input,
    receipt: { commandId: 'older', responseId: 'resp_older' },
  });
  expect(previousStart.items).toEqual([row('new')]);
});

it.each(['expired', 'cancelled'] as const)(
  'shows an active command’s %s outcome without recreating its optimistic bubble',
  (kind) => {
    const result = queuePresentation(active('b'), [message('b', true)], {
      ...queue(['b']),
      items: [],
      outcomes: [
        { commandId: 'b', responseId: 'resp_b', input: row('b').input, kind, terminal: true },
      ],
    });
    expect(result.items).toEqual([]);
    expect(result.messages).toEqual([]);
    expect(result.outcomes).toHaveLength(1);
  },
);

it('bridges retained command text while its active user frame is delayed', () => {
  const control: QueuedInputsControl = {
    ...queue([]),
    outcomes: [
      {
        commandId: 'b',
        responseId: 'resp_b',
        input: row('b').input,
        kind: 'starting',
        terminal: false,
      },
    ],
  };
  const result = queuePresentation(active('b'), [], control);
  expect(result.items).toEqual([]);
  expect(result.outcomes).toEqual([]);
  expect(result.messages).toEqual([
    expect.objectContaining({ content: row('b').input, queued: false }),
  ]);
});

it('does not sort a thousand history rows during ten live updates with a restored opener', () => {
  const { project } = createStreamTimeline();
  const previous = Array.from({ length: 1000 }, (_, index) => ({
    id: `history:${index}`,
    role: 'assistant' as const,
    status: 'complete' as const,
    content: 'Recorded answer',
    order: index,
  }));
  const reply = {
    id: 'reply',
    runId: '1',
    role: 'assistant' as const,
    status: 'streaming' as const,
    content: 'First fragment',
    order: 1000,
  };
  const queueState = queue(['b']);
  const started = { ...active('b'), messages: [...previous, reply] };
  const baseline = project(started, false, queuePresentation(started, [], queueState).messages);
  const sort = vi.spyOn(Array.prototype, 'sort');
  let projected = baseline;
  try {
    for (let index = 0; index < 10; index++) {
      const state = {
        ...started,
        messages: [...previous, { ...reply, content: `Piece ${index}` }],
      };
      const control =
        index === 9
          ? { ...queueState, items: [{ ...row('b'), input: 'Updated accepted text' }] }
          : queueState;
      projected = project(state, false, queuePresentation(state, [], control).messages);
    }
    expect(sort).not.toHaveBeenCalled();
  } finally {
    sort.mockRestore();
  }
  expect(projected.items[0]).toBe(baseline.items[0]);
  expect(projected.items[1000]).toMatchObject({
    kind: 'optimistic',
    item: { content: 'Updated accepted text' },
  });
  expect(projected.items[1001]).toMatchObject({ item: { content: 'Piece 9' } });
});
