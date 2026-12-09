import { act, cleanup, render } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { landingMascotAssets } from '../assets/brand/pixel/landing/assets';
import { AgentMascot } from './AgentMascot';
import type { AgentVisualAction } from './agentVisual';
import { agentMascotAssets } from './agentMascotAssets';
import type { MascotPlayback } from './useMascotFrame';

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function fixture(
  maxDurationMs?: number,
  artwork?: 'ready' | 'idea' | 'working' | 'love',
  clock?: MascotPlayback['clock'],
) {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'performance'] });
  const media = Object.assign(new EventTarget(), { matches: false });
  vi.stubGlobal('matchMedia', () => media);
  let visibility!: (entries: { isIntersecting: boolean }[]) => void;
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      constructor(callback: typeof visibility) {
        visibility = callback;
      }
      observe() {}
      disconnect() {}
    },
  );
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false);
  const scope = {};
  const element = (
    action: AgentVisualAction,
    playback = { scope, enabled: true, maxDurationMs, clock },
  ) => (
    <AgentMascot
      visual={{ action, label: action }}
      size={16}
      playback={playback}
      artwork={artwork && landingMascotAssets[artwork]}
    />
  );
  const view = render(element('working'));
  return {
    scope,
    show: (action: AgentVisualAction, current = scope, enabled = true) =>
      view.rerender(element(action, { scope: current, enabled, maxDurationMs, clock })),
    intersect: (...values: boolean[]) =>
      act(() => visibility(values.map((isIntersecting) => ({ isIntersecting })))),
    motion: (matches: boolean) =>
      act(() => {
        media.matches = matches;
        media.dispatchEvent(new Event('change'));
      }),
    hide: (value: boolean) =>
      act(() => {
        hidden.mockReturnValue(value);
        document.dispatchEvent(new Event('visibilitychange'));
      }),
    sprite: () =>
      view.container.querySelector<HTMLImageElement>('.agent-mascot__sprite img:last-child'),
  };
}

const advance = (ms: number) => act(() => vi.advanceTimersByTime(ms));
const cycle = (action: AgentVisualAction) =>
  agentMascotAssets[action].frameDurationsMs.reduce(
    (total: number, duration) => total + duration,
    0,
  );
const transformAt = (action: AgentVisualAction, elapsed: number) => {
  const offset = elapsed % cycle(action);
  let boundary = 0;
  const frame = agentMascotAssets[action].frameDurationsMs.findIndex((duration) => {
    boundary += duration;
    return offset < boundary;
  });
  return `translateX(${-frame * 16}px)`;
};

it('plays acceptance for the observed turn after a static turn-ended poster', () => {
  const player = fixture();
  player.intersect(true);
  player.show('ready', player.scope, false);
  expect(player.sprite()).toBeNull();
  player.show('love');
  advance(0);
  expect(player.sprite()).not.toBeNull();
});

it.each(['failed', 'love'] as const)(
  'plays one-shot %s for 1 cycle and settles on its poster',
  (action) => {
    const player = fixture();
    player.intersect(true);
    player.show(action);
    advance(0);
    expect(player.sprite()).not.toBeNull();
    advance(cycle(action) - 1);
    expect(player.sprite()).not.toBeNull();
    advance(1);
    expect(player.sprite()).toBeNull();
    expect(vi.getTimerCount()).toBe(0);
  },
);

it.each(['preparing', 'working'] as const)(
  'loops ongoing %s continuously past 4,000 ms, pauses/resumes cleanly, and stops when disabled or ready',
  (action) => {
    const player = fixture();
    player.show(action);
    player.intersect(true);
    advance(0);
    const seen = new Set<string>();
    let elapsed = 0;
    for (const checkpoint of [2100, 4000, 10000, 30000]) {
      advance(checkpoint - elapsed);
      elapsed = checkpoint;
      const sprite = player.sprite();
      expect(sprite).not.toBeNull();
      expect(sprite?.style.transform).toBe(transformAt(action, elapsed));
      seen.add(sprite!.style.transform);
    }
    const nextStep = agentMascotAssets[action].frameDurationsMs[0];
    advance(nextStep);
    elapsed += nextStep;
    const pausedFrame = player.sprite()?.style.transform;
    expect(pausedFrame).toBe(transformAt(action, elapsed));
    seen.add(pausedFrame!);
    expect(seen.size).toBeGreaterThan(1);

    for (const pause of [
      (paused: boolean) => player.intersect(!paused),
      (paused: boolean) => player.hide(paused),
      (paused: boolean) => player.motion(paused),
    ]) {
      pause(true);
      expect(player.sprite()).toBeNull();
      expect(vi.getTimerCount()).toBe(0);
      advance(5000);
      expect(player.sprite()).toBeNull();
      expect(vi.getTimerCount()).toBe(0);
      pause(false);
      advance(0);
      expect(player.sprite()?.style.transform).toBe(pausedFrame);
    }

    player.show(action, player.scope, false);
    expect(player.sprite()).toBeNull();
    expect(vi.getTimerCount()).toBe(0);

    player.show(action, player.scope, true);
    advance(0);
    expect(player.sprite()).not.toBeNull();

    player.show('ready', player.scope, false);
    expect(player.sprite()).toBeNull();
    expect(vi.getTimerCount()).toBe(0);
  },
);

it('schedules no frames until visible, pauses offscreen and in a hidden tab, and honors motion changes', () => {
  const player = fixture();
  player.intersect(true, false);
  expect(player.sprite()).toBeNull();
  expect(vi.getTimerCount()).toBe(0);
  player.motion(true);
  player.intersect(true);
  expect(vi.getTimerCount()).toBe(0);
  player.motion(false);
  advance(200);
  const frame = player.sprite()?.style.transform;
  expect(frame).toBe('translateX(-32px)');
  for (const setVisible of [(visible: boolean) => player.hide(!visible), player.intersect]) {
    setVisible(false);
    expect(vi.getTimerCount()).toBe(0);
    advance(5000);
    setVisible(true);
    advance(0);
    expect(player.sprite()?.style.transform).toBe(frame);
  }
  player.motion(true);
  expect(player.sprite()).toBeNull();
  expect(vi.getTimerCount()).toBe(0);
});

it.each(['same scope', 'scope round trip'])('ignores repeat completion in %s', (scenario) => {
  const player = fixture();
  player.intersect(true);
  player.show('love');
  advance(0);
  expect(player.sprite()).not.toBeNull();
  player.hide(true);
  player.hide(false);
  advance(cycle('love'));
  expect(player.sprite()).toBeNull();
  player.show('working', scenario === 'same scope' ? player.scope : {});
  player.show('love');
  advance(0);
  expect(player.sprite()).toBeNull();
});

it('bounds decorative playback across viewport pauses and settles on a static poster', () => {
  const player = fixture(4000);
  player.intersect(true);
  advance(3000);
  expect(player.sprite()).not.toBeNull();
  player.intersect(false);
  advance(5000);
  expect(player.sprite()).toBeNull();
  player.intersect(true);
  advance(999);
  expect(player.sprite()).not.toBeNull();
  advance(1);
  expect(player.sprite()).toBeNull();
  player.intersect(false);
  player.intersect(true);
  advance(5000);
  expect(player.sprite()).toBeNull();
  expect(vi.getTimerCount()).toBe(0);
});

it('keeps the landing phase through an offscreen interval without scheduling frames', () => {
  const player = fixture(undefined, 'ready', 'continuous');
  player.show('ready');
  player.intersect(true);
  advance(200);
  expect(player.sprite()?.style.transform).toBe('translateX(0px)');
  player.intersect(false);
  expect(player.sprite()).toBeNull();
  expect(vi.getTimerCount()).toBe(0);
  advance(1490);
  player.intersect(true);
  expect(player.sprite()?.style.transform).toBe('translateX(-48px)');
});

it('holds the landing Ready frame and continues looping after four seconds', () => {
  const player = fixture(undefined, 'ready');
  player.show('ready');
  player.intersect(true);
  advance(1299);
  expect(player.sprite()?.style.transform).toBe('translateX(0px)');
  for (const [step, frame] of [
    [1, 1],
    [156, 2],
    [156, 3],
    [156, 4],
    [624, 5],
    [208, 0],
  ] as const) {
    advance(step);
    expect(player.sprite()?.style.transform).toBe(`translateX(${-16 * frame}px)`);
  }
  advance(1400);
  expect(player.sprite()?.style.transform).toBe('translateX(-16px)');
  player.show('ready', player.scope, false);
  expect(player.sprite()).toBeNull();
  player.show('ready');
  advance(0);
  expect(player.sprite()?.style.transform).toBe('translateX(0px)');
});

it.each([
  ['idea', 2],
  ['love', 3],
] as const)(
  'starts decorative %s on the approved phase without needing an observed turn',
  (action, firstFrame) => {
    const player = fixture(4000, action);
    player.show(action, {});
    player.intersect(true);
    advance(0);
    expect(player.sprite()?.style.transform).toBe(`translateX(${-16 * firstFrame}px)`);
    advance(180);
    expect(player.sprite()?.style.transform).toBe(`translateX(${-16 * (firstFrame + 1)}px)`);
    player.motion(true);
    expect(player.sprite()).toBeNull();
  },
);
