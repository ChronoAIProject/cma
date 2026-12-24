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
