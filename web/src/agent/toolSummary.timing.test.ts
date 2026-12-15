import { expect, it } from 'vitest';
import type { ToolCall } from './model';
import { summarizeTools } from './toolSummary';

const start = '2026-11-05T14:33:00.000Z';
const finish = '2026-11-05T14:33:00.550Z';
const call = (extra: Partial<ToolCall> = {}): ToolCall => ({
  id: 'synthetic-tool',
  kind: 'execute',
  title: 'Check fixture',
  status: 'completed',
  startedAt: start,
  finishedAt: finish,
  ...extra,
});

it.each(['execute', 'read', 'search', 'edit', 'other'])(
  'retains same-instant %s timing at fractional precision',
  (kind) => {
    expect(summarizeTools([call({ kind, finishedAt: start })]).duration).toBe('<0.1s');
  },
);

it('adds a same-second command to a group with a recorded interval', () => {
  const at = '2026-11-05T14:33:00Z';
  const fast = call({ startedAt: at, finishedAt: at });
  const timed = call({ id: 'timed', startedAt: at, finishedAt: '2026-11-05T14:33:02Z' });
  expect(summarizeTools([fast]).duration).toBe('<1s');
  expect(summarizeTools([fast, timed]).duration).toBe('<4s');
});

it.each([
  { startedAt: undefined },
  { finishedAt: undefined },
  { startedAt: 'invalid' },
  { finishedAt: 'invalid' },
  { startedAt: finish, finishedAt: start },
])('keeps recorded time alongside an unusable interval: %j', (extra) => {
  const unknown = call({ id: 'second', ...extra });
  expect(summarizeTools([call(), unknown]).duration).toBe('0.6s');
  expect(summarizeTools([unknown]).duration).toBeUndefined();
});

it('keeps the sum of parallel tool intervals, including mixed tool kinds', () => {
  expect(
    summarizeTools([
      call(),
      call({ id: 'read', kind: 'read' }),
      call({ id: 'search', kind: 'search' }),
    ]),
  ).toMatchObject({
    label: 'Ran 1 command · Read 1 file · Searched 1 time',
    duration: '1.7s',
  });
});

it('does not imply fractional precision for whole-second timestamps, including mixed precision groups', () => {
  const seconds = call({ startedAt: '2026-11-05T14:33:00Z', finishedAt: '2026-11-05T14:33:02Z' });
  expect(summarizeTools([seconds]).duration).toBe('2s');
  expect(summarizeTools([seconds, call()]).duration).toBe('<4s');
});

it.each(['running', 'in_progress', 'future-status'])(
  'does not publish a final duration for %s tools',
  (status) => {
    expect(summarizeTools([call(), call({ status })]).duration).toBeUndefined();
  },
);

it.each(['cma-browser navigate https://example.test', 'xdotool click 1'])(
  'spans the recorded screen steps: %s',
  (title) => {
    const first = call({ title });
    const last = call({
      title,
      id: 'last',
      startedAt: '2026-11-05T14:33:02.000Z',
      finishedAt: '2026-11-05T14:33:03.000Z',
    });
    expect(summarizeTools([first, last]).duration).toBe('3s');
    const unrecorded = call({ title, id: 'unrecorded', startedAt: undefined });
    const instant = call({ title, id: 'instant', finishedAt: start });
    expect(summarizeTools([unrecorded, first, last]).duration).toBe('3s');
    expect(summarizeTools([first, unrecorded, last]).duration).toBe('3s');
    expect(summarizeTools([first, last, unrecorded]).duration).toBe('3s');
    expect(summarizeTools([first, last, instant]).duration).toBe('3s');
    expect(summarizeTools([unrecorded]).duration).toBeUndefined();
    expect(summarizeTools([instant]).duration).toBe('<0.1s');
    expect(summarizeTools([first, { ...last, status: 'running' }]).duration).toBeUndefined();
  },
);
