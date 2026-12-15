import { fireEvent, render, screen, within } from '@testing-library/react';
import { expect, it } from 'vitest';
import { ToolCallGroup } from './ToolCallRows';
import { OperationOutput } from './environment/OperationOutput';
import type { ToolCall } from './model';

const start = '2026-11-05T14:33:00.000Z';
const timed: ToolCall = {
  id: 'timed',
  title: 'Check fixture',
  kind: 'execute',
  status: 'completed',
  startedAt: start,
  finishedAt: '2026-11-05T14:33:00.020Z',
};
const unknown: ToolCall = {
  ...timed,
  id: 'unknown',
  title: 'Read fixture',
  kind: 'read',
  finishedAt: undefined,
};

function renderGroup(items: readonly ToolCall[]) {
  render(<ToolCallGroup group={{ kind: 'tools', id: 'tools:timed', items, failed: false }} />);
}

it('shows partial group timing coverage and omits unrecorded row timing', () => {
  renderGroup([timed, unknown]);
  const toggle = screen.getByRole('button', {
    name: 'Ran 1 command · Read 1 file <0.1s · 1/2 timed',
  });
  expect(within(toggle).getByTitle('Sum of recorded tool intervals · 1/2 timed')).toHaveTextContent(
    /^<0\.1s · 1\/2 timed$/,
  );
  fireEvent.click(toggle);
  const known = screen.getByRole('article', { name: 'Tool call: Check fixture' });
  const missing = screen.getByRole('article', { name: 'Tool call: Read fixture' });
  expect(within(known).getByText('<0.1s')).toBeVisible();
  expect(within(missing).queryByTitle('Recorded tool interval')).not.toBeInTheDocument();
  for (const row of [known, missing])
    expect(within(row).getByRole('img', { name: 'Completed' })).toBeVisible();
  expect(document.body).not.toHaveTextContent('0.0s');
});

it.each([
  ['invalid', '2026-02-29T14:33:00.020Z'],
  ['reversed', '2026-11-05T14:32:59.999Z'],
])('excludes a call with %s timing from the coverage count', (_name, finishedAt) => {
  renderGroup([timed, { ...unknown, finishedAt }]);
  const toggle = screen.getByRole('button', {
    name: 'Ran 1 command · Read 1 file <0.1s · 1/2 timed',
  });
  expect(within(toggle).getByTitle('Sum of recorded tool intervals · 1/2 timed')).toBeVisible();
});

it.each([
  ['all intervals are missing', { ...timed, startedAt: undefined }, unknown],
  ['a call is pending', timed, { ...unknown, status: 'running', finishedAt: timed.finishedAt }],
])('omits group timing when %s', (_name, first, second) => {
  renderGroup([first, second]);
  const toggle = screen.getByRole('button', { name: /^Ran 1 command · Read 1 file$/ });
  expect(within(toggle).queryByTitle(/recorded tool intervals/i)).not.toBeInTheDocument();
});

it('uses the existing duration and title when every call is timed', () => {
  renderGroup([timed, { ...unknown, finishedAt: '2026-11-05T14:33:00.500Z' }]);
  const toggle = screen.getByRole('button', { name: /^Ran 1 command · Read 1 file 0\.5s$/ });
  expect(within(toggle).getByTitle('Sum of recorded tool intervals')).toHaveTextContent(/^0\.5s$/);
});

it.each([
  ['Browser', 'cma-browser navigate https://example.test'],
  ['Desktop', 'xdotool click 1'],
])('qualifies a partial %s interval as a recorded screen span', (application, title) => {
  renderGroup([{ ...timed, title }, { ...unknown, kind: 'execute', title }]);
  const toggle = screen.getByRole('button', {
    name: `Checked it in ${application} · 2 steps <0.1s · 1/2 timed`,
  });
  expect(
    within(toggle).getByTitle('Recorded interval from earliest start to latest finish · 1/2 timed'),
  ).toHaveTextContent(/^<0\.1s · 1\/2 timed$/);
});

it('uses the same recorded timing in Operations without changing tool outcomes', () => {
  render(<OperationOutput active toolCalls={[timed, { ...unknown, kind: 'execute' }]} />);
  expect(screen.getByText('<0.1s')).toBeVisible();
  const missing = screen.getByRole('article', { name: 'Operation: Read fixture' });
  expect(within(missing).queryByTitle('Recorded tool interval')).not.toBeInTheDocument();
  expect(screen.getAllByText('Completed')).toHaveLength(2);
});
