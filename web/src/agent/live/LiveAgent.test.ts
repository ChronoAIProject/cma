import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import type { CmaWebClient } from '../../api/client';
import { AGENT_DETAIL, AGENT_TRANSCRIPT } from '../../test/agent';
import { createReadRuntime } from '../../data/readRuntime';
import { workspaceFixture } from '../../test/hierarchy';
import type { AgentResourceState } from '../controllerTypes';
import { conversationFromTranscript, type ConversationState } from '../conversation';
import type { AgentV2Session } from '../transport/client';
import { agentTransportJournal } from '../transport/journal';
import type { Commands, Connection } from './connection';
import { LiveAgent, LiveAgents } from './LiveAgent';
import { confirmed } from './openLive.fixture';
import { STOP_OVERDUE_MS } from './stop';

type Ready = Extract<AgentResourceState, { status: 'ready' }>;

const client = {} as CmaWebClient;
const target = { turn: '1', responseId: 'resp_1' };
const running: Partial<ConversationState> = {
  activeRunId: '1',
  responseBinding: { responseId: 'resp_1', commandId: 'cmd_1', turnSequence: 1 },
};
const body = {
  command: { type: 'cancel' },
  turn_sequence: 1,
  expected_agent_revision: 10,
} as const;

const accepted = [{ state: 'accepted', commandId: 'cmd_stop' }] as const;

function session() {
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  journal.select(true);
  return { journal } as AgentV2Session;
}

function ready(conversation: Partial<ConversationState> = running, v2 = session()): Ready {
  return {
    status: 'ready',
    detail: { ...AGENT_DETAIL, id: 'agt_1' },
    workspace: workspaceFixture(),
    conversation: {
      ...conversationFromTranscript(AGENT_TRANSCRIPT),
      agentCursor: 'position 1',
      ...conversation,
    },
    v2,
  };
}

function save(v2: AgentV2Session) {
  return v2.journal.retainControl({ key: 'one', responseId: 'resp_1', commandId: null, body });
}

function open(state?: Ready) {
  const agent = new LiveAgents(client, createReadRuntime()).find('agt_1');
  const close = agent.start();
  if (state) agent.update(state);
  return { agent, close };
}

const phase = (agent: LiveAgent) => agent.snapshot().stop.phase;

beforeEach(() => {
  sessionStorage.clear();
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

describe('snapshot', () => {
  it('is the same object until something changed', () => {
    const { agent } = open(ready());
    const changed = vi.fn();
    agent.subscribe(changed);
    const first = agent.snapshot();
    agent.update((state) => state);
    agent.report({ type: 'time', at: Date.now() });
    agent.report({ type: 'pressed', target: { ...target, responseId: 'resp_9' } });
    expect(agent.snapshot()).toBe(first);
    expect(changed).not.toHaveBeenCalled();

    agent.update((state) => ({ ...state }));
    expect(agent.snapshot()).not.toBe(first);
    expect(agent.snapshot().stop).toBe(first.stop);
    expect(changed).toHaveBeenCalledOnce();
  });

  it('changes only while the Agent is open', () => {
    const { agent, close } = open(ready());
    close();
    const before = agent.snapshot();
    agent.update({ status: 'loading' });
    expect(agent.snapshot()).toBe(before);
    agent.start();
    agent.update({ status: 'loading' });
    expect(agent.snapshot().state).toEqual({ status: 'loading' });
  });
});

describe('the last conversations', () => {
  const show = (agents: LiveAgents, id: string) => {
    const agent = agents.find(id);
    const close = agent.start();
    agent.update({ ...ready(), detail: { ...AGENT_DETAIL, id } });
    close();
    return agent;
  };

  it('keeps six and forgets the one opened longest ago', () => {
    const agents = new LiveAgents(client, createReadRuntime());
    const ids = ['a', 'b', 'c', 'd', 'e', 'f'];
    const shown = ids.map((id) => show(agents, id));
    expect(ids.map((id) => agents.find(id))).toEqual(shown);
    show(agents, 'a');
    show(agents, 'g');
    expect(agents.find('b').snapshot().state).toEqual({ status: 'loading' });
    expect(agents.find('a').snapshot().state.status).toBe('ready');
  });

  it('does not keep an Agent because it was looked up or could not be read', () => {
    const agents = new LiveAgents(client, createReadRuntime());
    expect(agents.find('a')).not.toBe(agents.find('a'));
    const agent = show(agents, 'a');
    expect(agents.find('a')).toBe(agent);
    agent.start();
    agent.update({ status: 'error', message: 'Gone' });
    expect(agents.find('a')).not.toBe(agent);
    expect(agents.find(undefined).snapshot().state).toEqual({ status: 'idle' });
  });
});

describe('Stop', () => {
  it('starts from what the tab saved', () => {
    const v2 = session();
    save(v2);
    const { agent } = open(ready(running, v2));
    expect(agent.snapshot().stop).toEqual({
      phase: 'needs_recovery',
      withMessage: false,
      action: 'retry',
    });
  });

  it('survives a reload of the conversation and keeps its first moment', () => {
    const { agent } = open(ready());
    agent.requestStop({ type: 'pressed', target })!({ saved: accepted });
    const waiting = agent.snapshot().stop;
    expect(waiting.phase).toBe('stopping');
    vi.advanceTimersByTime(STOP_OVERDUE_MS - 1);
    agent.update({ status: 'loading' });
    const v2 = session();
    save(v2);
    v2.journal.acceptedControl('one', 'cmd_stop');
    agent.update({ ...ready({ activeRunId: undefined }, v2), historyLoading: true });
    expect(agent.snapshot().stop).toBe(waiting);
    agent.update(ready(running, v2));
    expect(agent.snapshot().stop).toBe(waiting);
    vi.advanceTimersByTime(1);
    expect(agent.snapshot().stop).toMatchObject({ phase: 'stopping', overdue: true });
  });

  it.each([{}, { historyLoading: true as const }])(
    'is gone when a reload finds the response closed: %o',
    (history) => {
      const { agent } = open(ready());
      agent.requestStop({ type: 'pressed', target })!({ saved: accepted });
      agent.update({ status: 'loading' });
      const closed = { activeRunId: undefined, lastClosedResponse: running.responseBinding };
      agent.update({ ...ready(closed), ...history });
      expect(agent.snapshot().stop).toEqual({ phase: 'unavailable', reason: 'idle' });
    },
  );

  it('runs no clock for an Agent that is not open', () => {
    const { agent, close } = open(ready());
    const timers = vi.getTimerCount();
    agent.requestStop({ type: 'pressed', target })!({ saved: accepted });
    expect(vi.getTimerCount()).toBe(timers + 1);
    close();
    expect(vi.getTimerCount()).toBe(timers);
    vi.advanceTimersByTime(2 * STOP_OVERDUE_MS);
    agent.start();
    vi.advanceTimersByTime(0);
    expect(agent.snapshot().stop).toMatchObject({ phase: 'stopping', overdue: true });
  });

  it('lets only the newest request report its end', () => {
    const { agent } = open(ready());
    const first = agent.requestStop({ type: 'pressed', target })!;
    const second = agent.requestStop({ type: 'pressed', target, takeover: true })!;
    first({});
    expect(phase(agent)).toBe('sending');
    second({ saved: [{ state: 'repeatable' }] });
    first({ saved: accepted });
    expect(phase(agent)).toBe('needs_recovery');
  });

  it('offers the next step by itself once the time that the server has named is over', () => {
    const { agent, close } = open(ready());
    const again = { type: 'continued', target, action: 'retry' } as const;
    const refuse = (seconds: number) =>
      agent.requestStop({ type: 'pressed', target, takeover: true })!({
        retryAt: Date.now() + seconds * 1000,
      });
    refuse(5);
    const changed = vi.fn();
    agent.subscribe(changed);
    vi.advanceTimersByTime(4999);
    expect(agent.snapshot().stop).toMatchObject({ phase: 'needs_recovery', waiting: true });
    expect(agent.requestStop(again)).toBeUndefined();
    expect(changed).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(changed).toHaveBeenCalledOnce();
    expect(agent.snapshot().stop).toMatchObject({ phase: 'needs_recovery', waiting: undefined });

    // The time goes on while another Agent is open.
    refuse(5);
    close();
    vi.advanceTimersByTime(5000);
    agent.start();
    vi.advanceTimersByTime(0);
    expect(agent.requestStop(again)).toBeTypeOf('function');
  });

  it('answers a press with nothing while a Stop is on its way', () => {
    const { agent } = open(ready());
    agent.requestStop({ type: 'pressed', target })!({ saved: accepted });
    const waiting = agent.snapshot();
    const ended = vi.fn();
    expect(agent.requestStop({ type: 'pressed', target }, ended)).toBeUndefined();
    expect(agent.snapshot()).toBe(waiting);
    // Nothing was registered, so the end of the response concerns nobody.
    agent.update(ready({ activeRunId: undefined, lastClosedResponse: running.responseBinding }));
    expect(ended).not.toHaveBeenCalled();
  });

  it('keeps a refusal until the conversation was read again', () => {
    const { agent } = open(ready());
    agent.requestStop({ type: 'pressed', target })!({ refused: 'unsupported' });
    agent.update(ready());
    expect(agent.snapshot().stop).toEqual({ phase: 'unavailable', reason: 'unsupported' });
    expect(agent.requestStop({ type: 'pressed', target })).toBeUndefined();
    agent.update(ready(), true);
    expect(phase(agent)).toBe('ready');
  });

  it('cancels a request whose response ended and clears its record', () => {
    const v2 = session();
    const { agent } = open(ready(running, v2));
    save(v2);
    const ended = vi.fn();
    const end = agent.requestStop({ type: 'pressed', target }, ended)!;
    agent.update((state) => ({
      ...(state as Ready),
      conversation: {
        ...(state as Ready).conversation,
        activeRunId: undefined,
        lastClosedResponse: running.responseBinding,
      },
    }));
    expect(ended).toHaveBeenCalledOnce();
    expect(agent.running).toBeUndefined();
    expect(v2.journal.readControl()).toBeNull();
    end({ saved: [{ state: 'repeatable' }] });
    expect(agent.snapshot().stop).toEqual({ phase: 'unavailable', reason: 'idle' });
  });

  it('keeps facts that arrive before the running response is known', () => {
    const v2 = session();
    save(v2);
    const { agent } = open(ready({ activeRunId: undefined }, v2));
    const end = agent.requestStop({ type: 'continued', target, action: 'check' })!;
    agent.update(ready(running, v2));
    expect(phase(agent)).toBe('checking');
    agent.report({ type: 'delivery', target, commandId: 'cmd_stop', result: 'delivered' });
    end({ saved: accepted });
    expect(phase(agent)).toBe('stopping');
  });

  it('applies a delivery that was observed before the response was known', () => {
    const v2 = session();
    save(v2);
    v2.journal.acceptedControl('one', 'cmd_stop');
    const { agent } = open(ready({ activeRunId: undefined }, v2));
    agent.report({ type: 'delivery', target, commandId: 'cmd_stop', result: 'failed' });
    agent.update(ready(running, v2));
    expect(phase(agent)).toBe('failed');
  });
});

describe('a Stop that was saved without an answer', () => {
  const advance = (ms = 0) => vi.advanceTimersByTimeAsync(ms);
  const checkingAccess = { ...confirmed, checking: true };

  /** The Agent opens with such a Stop. The server refuses the lookup, or does not answer. */
  async function opened(refusal?: ApiError) {
    const v2 = session();
    save(v2);
    const { conversation, detail, workspace } = ready(running, v2);
    const findStop = vi.fn<Commands['findStop']>(
      (signal) =>
        new Promise((_, reject) => {
          signal.addEventListener('abort', () => reject(signal.reason as Error));
        }),
    );
    if (refusal) findStop.mockRejectedValueOnce(refusal);
    const connection: Connection = {
      load: async (_, show) =>
        show({ details: { detail, workspace }, history: 'complete', change: () => conversation }),
      readDetails: async () => ({ detail, workspace }),
      readDetail: async () => detail,
      canFollow: () => true,
      follow: () => new Promise(() => {}),
      commands: { status: () => new Promise(() => {}), findStop },
      session: v2,
    };
    const connect = async () => ({ connection });
    const agent = new LiveAgent('agt_1', { status: 'loading' }, vi.fn(), connect, vi.fn());
    const start = () => {
      const close = agent.start();
      agent.permit(confirmed);
      return close;
    };
    const close = start();
    await advance();
    expect(findStop).toHaveBeenCalledOnce();
    expect(phase(agent)).toBe(refusal ? 'needs_recovery' : 'checking');
    return { agent, v2, findStop, start, close };
  }

  it('leaves the answer to a person who asks before the lookup can go on', async () => {
    const { agent, v2, findStop } = await opened();
    agent.permit(checkingAccess);
    await advance();
    expect(phase(agent)).toBe('needs_recovery');
    const end = agent.requestStop({ type: 'continued', target, action: 'check' })!;
    agent.permit(confirmed);
    await advance(5000);
    expect(findStop).toHaveBeenCalledOnce();
    v2.journal.acceptedControl('one', 'cmd_stop');
    end({ saved: accepted });
    expect(phase(agent)).toBe('stopping');
  });

  it('looks again each time access comes back, but not after a check of the access', async () => {
    const { agent, findStop } = await opened(new ApiError(500, 'Broken'));
    agent.permit(checkingAccess);
    agent.permit(confirmed);
    await advance();
    expect(findStop).toHaveBeenCalledOnce();
    agent.permit(undefined);
    agent.permit(checkingAccess);
    await advance();
    expect(findStop).toHaveBeenCalledOnce();
    agent.permit(confirmed);
    await advance();
    expect(findStop).toHaveBeenCalledTimes(2);
  });

  it('goes on with the lookup if access is confirmed before that has noticed the end', async () => {
    const { agent, findStop } = await opened();
    agent.permit(checkingAccess);
    agent.permit(confirmed);
    await advance();
    expect(findStop).toHaveBeenCalledTimes(2);
    expect(phase(agent)).toBe('checking');
  });

  it.each(['a person', 'the lookup'])(
    'keeps the time that the server has named to %s, also over another Agent',
    async (who) => {
      const busy = new ApiError(429, 'Busy', 'rate_limited', undefined, 20_000);
      const { agent, findStop, start, close } = await opened(
        who === 'the lookup' ? busy : undefined,
      );
      if (who === 'a person') {
        agent.permit(checkingAccess);
        await advance();
        const end = agent.requestStop({ type: 'continued', target, action: 'check' })!;
        agent.permit(confirmed);
        end({ saved: [{ state: 'unanswered' }], retryAt: Date.now() + 20_000 });
      }
      close();
      await advance(5000);
      start();
      await advance(14_999);
      expect(findStop).toHaveBeenCalledOnce();
      await advance(1);
      expect(findStop).toHaveBeenCalledTimes(2);
    },
  );
});
