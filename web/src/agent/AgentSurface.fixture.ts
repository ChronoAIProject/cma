import { vi } from 'vitest';
import type { AgentController, AgentResourceState } from './controller';
import type { ConversationState } from './conversation';
import { noInput, readyStop } from './live';
import type { MessageCommands } from './useAgentMessages';

/** Takes every press. Nothing is sent, and what the page shows comes from `input`. */
export function messageCommands(overrides: Partial<MessageCommands> = {}): MessageCommands {
  return {
    send: vi.fn(() => true),
    interruption: vi.fn(async () => undefined),
    act: vi.fn(async () => {}),
    change: vi.fn(async () => {}),
    repeatChange: vi.fn(async () => {}),
    discardChange: vi.fn(),
    readListAgain: vi.fn(),
    attachBox: vi.fn(() => () => {}),
    boxEmptied: vi.fn(),
    ...overrides,
  };
}

export function controller(
  state: AgentResourceState,
  conversation?: ConversationState,
  overrides: Partial<AgentController> = {},
): AgentController {
  return {
    stop: readyStop,
    inputAvailability: { allowed: true },
    resourceAvailability: { state: 'live', runtimeVersion: 'runtime-one' },
    state:
      state.status === 'ready' && conversation !== undefined ? { ...state, conversation } : state,
    reload: vi.fn(),
    accountChanged: vi.fn(),
    refreshDetail: vi.fn(),
    clearActionError: vi.fn(),
    input: noInput,
    messages: messageCommands(),
    interrupt: vi.fn().mockResolvedValue(undefined),
    approve: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  };
}
