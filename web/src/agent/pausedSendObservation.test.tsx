import { ApiError } from '@cma/client';
import { afterEach, expect, it, vi } from 'vitest';
import { currentSandboxReadVersion } from '../data/resourceAccess';
import { sandboxFixture } from '../test/hierarchy';
import {
  createPausedSendObservation,
  pausedSendRefused,
  trackPausedSend,
} from './pausedSendObservation';

afterEach(() => vi.restoreAllMocks());

it('uses the dispatch boundary and the original monotonic window', () => {
  const clock = vi.spyOn(performance, 'now').mockReturnValue(100);
  const wake = vi.fn();
  const observation = createPausedSendObservation({ agent: 'agent' });
  const leave = observation.activate();
  const boundary = currentSandboxReadVersion();
  const action = trackPausedSend(() => observation.dispatch(wake));
  expect(observation.activity()).toBeUndefined();
  action.dispatch();
  expect(wake).toHaveBeenCalledOnce();
  const attempt = observation.activity();
  expect(attempt?.expiresAt).toBe(30_100);
  action.identify({ commandId: 'command', responseId: 'response' });
  observation.observeTerminal({ commandId: 'other-command', responseId: 'response' });
  observation.observe({ readVersion: boundary, value: sandboxFixture('active') });
  observation.observe({ readVersion: boundary + 1, value: sandboxFixture('paused') });
  clock.mockReturnValue(30_099);
  expect(observation.activity()).toBe(attempt);
  clock.mockReturnValue(30_100);
  expect(observation.activity()).toBeUndefined();
  leave();
  expect(observation.dispatch(wake)).toBeUndefined();
  expect(wake).toHaveBeenCalledOnce();
});

it('ends the current attempt on post-dispatch lifecycle proof or matching terminal evidence', () => {
  const observation = createPausedSendObservation({ agent: 'agent' });
  observation.activate();
  const first = observation.dispatch(vi.fn());
  const newer = observation.dispatch(vi.fn());
  first?.settle();
  expect(observation.activity()).toBeDefined();
  observation.observe({
    readVersion: currentSandboxReadVersion() + 1,
    value: sandboxFixture('reviving'),
  });
  expect(observation.activity()).toBeUndefined();
  const command = { commandId: 'command', responseId: 'response' };
  const third = observation.dispatch(vi.fn());
  newer?.identify(command);
  observation.observeTerminal(command);
  expect(observation.activity()).toBeDefined();
  third?.identify(command);
  expect(observation.activity()).toBeUndefined();
});

it('keeps an uncertain outcome eligible and classifies a definitive pre-write refusal', () => {
  expect(pausedSendRefused(new ApiError(503, 'Unavailable'))).toBe(false);
  expect(pausedSendRefused(new ApiError(403, 'Denied'))).toBe(true);
  expect(pausedSendRefused(new ApiError(409, 'Refused', 'agent_command_not_admissible'))).toBe(
    true,
  );
});
