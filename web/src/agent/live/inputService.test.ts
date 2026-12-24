import { createClient } from '@cma/client';
import { expect, it } from 'vitest';
import { inputService } from './inputService.fixture';

const failure = { class: 'agent_turn_failed', detail: 'The Agent could not finish.' };
const approval = { type: 'approval_requested', approval_id: 'approval-1', action: 'Run tests' };

type Service = ReturnType<typeof inputService>;
type Admitted = Service['admitted'][number];
const add = (kind: object) => (service: Service, command: Admitted) =>
  service.history('agt_1').add({ ...kind, turn_sequence: command.turn });

/** Every state of a turn, as the table of the fixture lists it. */
it.each<[string, (service: Service, command: Admitted) => void, object]>([
  ['running', () => {}, { type: 'active' }],
  ['waiting for an approval', add(approval), { type: 'active' }],
  ['completed', (service, command) => service.finish(command), { type: 'completed' }],
  ['failed', add({ type: 'turn_failed', failure }), { type: 'failed', failure }],
  [
    'stopped',
    (service, command) => service.finish(command, 'turn_cancelled'),
    { type: 'interrupted' },
  ],
  ['lost', (service, command) => service.lose(command), { type: 'interrupted' }],
])('the transcript has a turn that is %s', async (_, arrange, outcome) => {
  for (const shared of [false, true]) {
    const service = inputService();
    service.state.shared = shared;
    const command = service.admitElsewhere('First');
    service.admitElsewhere('Second, still waiting');
    service.start(command);
    service.history('agt_1').add({ type: 'message', role: 'user', content: 'Joined later' });
    arrange(service, command);

    const read = await service.connect().readAgentTranscript('agt_1');
    expect(read.throughSeq).toBe(service.history('agt_1').items.length);
    expect(read.turns).toHaveLength(1);
    const [turn] = read.turns;
    expect(turn).toMatchObject({ turnSequence: 1, ownerMessage: 'First', outcome });
    expect('at' in turn!.outcome).toBe(turn!.outcome.type !== 'active');
    expect(turn!.messages.map((row) => [row.content, row.commandId])).toEqual([
      ['First', shared ? undefined : 'cmd_1'],
      ['Joined later', undefined],
      ...(turn!.outcome.type === 'completed' ? [['Answer to First', undefined]] : []),
    ]);
  }
});

it('the transcript has no message without a turn', async () => {
  const service = inputService();
  service.expire(service.admitElsewhere('Expired'));
  service.admitElsewhere('Waiting');
  const read = await service.connect().readAgentTranscript('agt_1');
  expect(read).toEqual({ agentId: 'agt_1', throughSeq: 0, turns: [] });
});

const agent = 'agt_1';
const responses = (service: Service) => createClient({ fetch: service.fetch }).responsesV2;

it('gives a list in pages of four, in the order in which the messages were admitted', async () => {
  const service = inputService();
  const names = ['1', '2', '3', '4', '5', '6', '7', '8', '9'];
  const commands = names.map((text) => service.admitElsewhere(text));
  const reads = (path: string) =>
    service.requests.filter(({ request }) => request.endsWith(path)).length;
  const { data } = await responses(service).listQueuedInputs(agent);
  expect([data.map(({ text }) => text), reads('/queued-inputs')]).toEqual([names, 3]);

  for (const command of commands.slice(1, 6)) service.park(command);
  const first = await responses(service).listCommandReviews(agent);
  const rows = first!.data.map((row) => [row.command_id, row.status, row.delivery]);
  expect(rows).toEqual([2, 3, 4, 5].map((n) => [`cmd_${n}`, 'in_progress', 'dispatch_fenced']));
  const second = await responses(service).listCommandReviews(agent, { after: first!.next_after! });
  expect(second).toMatchObject({ data: [{ command_id: 'cmd_6' }], next_after: null });
  expect(await responses(service).readCommand('cmd_6')).toMatchObject({ review_required: true });
});

it('says for certain that a change came too late only if its message has changed since', async () => {
  const service = inputService();
  const command = service.admitElsewhere('Hello');
  const change = (key: string, revision: number, text = 'Better') =>
    responses(service).editQueuedInput(
      agent,
      'resp_1',
      { source_command_id: 'cmd_1', expected_command_revision: revision, text },
      { idempotencyKey: key },
    );
  const remove = (key: string, revision: number) =>
    responses(service).cancelQueuedResponse(
      agent,
      'resp_1',
      { source_command_id: 'cmd_1', expected_command_revision: revision },
      { idempotencyKey: key },
    );
  const read = command.revision;
  service.start(command);
  await expect(change('edit-1', read)).rejects.toMatchObject({ code: 'queued_input_not_admitted' });
  await expect(remove('removal-1', read)).rejects.toMatchObject({
    code: 'queued_response_cancellation_not_admitted',
  });
  await expect(change('edit-2', command.revision)).rejects.toMatchObject({
    code: 'queued_input_conflict',
  });
  await expect(remove('removal-2', command.revision)).rejects.toMatchObject({
    code: 'queued_response_cancellation_conflict',
  });
});
