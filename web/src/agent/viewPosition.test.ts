import { afterEach, expect, it, vi } from 'vitest';
import { AgentViewPositions } from './viewPosition';

const key = 'cma:agent-reading-positions';

afterEach(() => {
  vi.restoreAllMocks();
  sessionStorage.clear();
});

it('retains at most six positions across reload for the same account in the tab', () => {
  const positions = new AgentViewPositions('reader');
  for (let index = 1; index <= 7; index += 1) {
    const position = positions.forAgent(`agent-${index}`)!;
    Object.assign(position, {
      pinned: false,
      top: index * 100,
      anchor: { key: `message:event:${index}`, offset: -10 },
    });
    position.persist?.();
  }
  const reloaded = new AgentViewPositions('reader');
  expect(reloaded.forAgent('agent-7')).toMatchObject({
    pinned: false,
    top: 700,
    anchor: { key: 'message:event:7', offset: -10 },
  });
  expect(reloaded.forAgent('agent-1')).toMatchObject({ top: 0, pinned: true });
  expect(new AgentViewPositions('other-reader').forAgent('agent-7')).toMatchObject({
    top: 0,
    pinned: true,
  });
});

it.each([
  'invalid JSON',
  JSON.stringify({ owner: 'reader', positions: [['agent', { top: -10, pinned: false }]] }),
  JSON.stringify({
    owner: 'reader',
    positions: [['agent', { top: 50, pinned: false, anchor: { key: 'local:0', offset: 5 } }]],
  }),
])('starts at the end when the stored position is invalid', (stored) => {
  sessionStorage.setItem(key, stored);
  vi.spyOn(console, 'debug').mockImplementation(() => {});
  expect(new AgentViewPositions('reader').forAgent('agent')).toMatchObject({
    top: 0,
    pinned: true,
  });
});

it('keeps the in-memory position when tab storage rejects writes', () => {
  const positions = new AgentViewPositions('reader');
  const position = positions.forAgent('agent')!;
  const write = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new DOMException('Fixture quota', 'QuotaExceededError');
  });
  vi.spyOn(console, 'debug').mockImplementation(() => {});
  position.top = 40;
  position.pinned = false;
  position.persist?.();
  position.persist?.();
  expect(write).toHaveBeenCalledOnce();
  expect(positions.forAgent('agent')).toMatchObject({ top: 40, pinned: false });
});
