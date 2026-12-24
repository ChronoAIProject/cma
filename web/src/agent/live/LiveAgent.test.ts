import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { CmaWebClient } from '../../api/client';
import { AGENT_DETAIL, AGENT_TRANSCRIPT } from '../../test/agent';
import { workspaceFixture } from '../../test/hierarchy';
import type { AgentResourceState } from '../controllerTypes';
import { conversationFromTranscript, type ConversationState } from '../conversation';
import type { AgentV2Session } from '../transport/client';
import { agentTransportJournal } from '../transport/journal';
import { LiveAgents } from './LiveAgent';

type Ready = Extract<AgentResourceState, { status: 'ready' }>;

const client = {} as CmaWebClient;
const responseEnded = vi.fn();
const running: Partial<ConversationState> = {
  activeRunId: '1',
  responseBinding: { responseId: 'resp_1', commandId: 'cmd_1', turnSequence: 1 },
};
const ended = { activeRunId: undefined, lastClosedResponse: running.responseBinding };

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
    conversation: { ...conversationFromTranscript(AGENT_TRANSCRIPT), ...conversation },
    v2,
  };
}

function open(state: Ready) {
  const agent = new LiveAgents(client).find('agt_1');
  const close = agent.start(responseEnded);
  agent.update(state);
  return { agent, close };
}

beforeEach(() => {
  sessionStorage.clear();
  responseEnded.mockClear();
});

describe('snapshot', () => {
  it('is the same object until something changed', () => {
    const { agent } = open(ready());
    const changed = vi.fn();
    agent.subscribe(changed);
    const first = agent.snapshot();
    agent.update((state) => state);
    expect(agent.snapshot()).toBe(first);
    expect(changed).not.toHaveBeenCalled();

    agent.update((state) => ({ ...state }));
    expect(agent.snapshot()).not.toBe(first);
    expect(changed).toHaveBeenCalledOnce();
  });

  it('changes only while the Agent is open', () => {
    const { agent, close } = open(ready());
    close();
    const before = agent.snapshot();
    agent.update({ status: 'loading' });
    expect(agent.snapshot()).toBe(before);
    agent.start(responseEnded);
    agent.update({ status: 'loading' });
    expect(agent.snapshot().state).toEqual({ status: 'loading' });
  });
});

describe('the last conversations', () => {
  const show = (agents: LiveAgents, id: string) => {
    const agent = agents.find(id);
    const close = agent.start(responseEnded);
    agent.update({ ...ready(), detail: { ...AGENT_DETAIL, id } });
    close();
    return agent;
  };

  it('keeps six and forgets the one opened longest ago', () => {
    const agents = new LiveAgents(client);
    const ids = ['a', 'b', 'c', 'd', 'e', 'f'];
    const shown = ids.map((id) => show(agents, id));
    expect(ids.map((id) => agents.find(id))).toEqual(shown);
    show(agents, 'a');
    show(agents, 'g');
    expect(agents.find('b').snapshot().state).toEqual({ status: 'loading' });
    expect(agents.find('a').snapshot().state.status).toBe('ready');
  });

  it('does not keep an Agent because it was looked up or could not be read', () => {
    const agents = new LiveAgents(client);
    expect(agents.find('a')).not.toBe(agents.find('a'));
    const agent = show(agents, 'a');
    expect(agents.find('a')).toBe(agent);
    agent.start(responseEnded);
    agent.update({ status: 'error', message: 'Gone' });
    expect(agents.find('a')).not.toBe(agent);
    expect(agents.find(undefined).snapshot().state).toEqual({ status: 'idle' });
  });
});

describe('the end of a response', () => {
  it('removes its saved Stop before anything shows the end', () => {
    const v2 = session();
    const { agent } = open(ready(running, v2));
    v2.journal.retainControl({
      key: 'one',
      responseId: 'resp_1',
      commandId: null,
      body: { command: { type: 'cancel' }, turn_sequence: 1, expected_agent_revision: 10 },
    });
    const seen = vi.fn(() => v2.journal.readControl());
    agent.subscribe(seen);
    agent.update(ready(ended, v2));
    expect(seen).toHaveReturnedWith(null);
    expect(responseEnded).toHaveBeenCalledExactlyOnceWith(true);
  });

  it('is reported once and only for the response that was running', () => {
    const v2 = session();
    const { agent } = open(ready(running, v2));
    agent.update(ready(ended, v2));
    agent.update((state) => ({ ...state }));
    expect(responseEnded).toHaveBeenCalledExactlyOnceWith(false);
    open(ready(ended));
    expect(responseEnded).toHaveBeenCalledOnce();
  });
});
