import { render, screen } from '@testing-library/react';
import { expect, it } from 'vitest';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { taskStateMeta, observedTaskStatus } from './taskStatus';

it('keeps an in-progress Sandbox pause distinct from a completed pause for the selected task', () => {
  const agent = { ...workspaceFixture().agents[0]!, status: 'working' as const };
  expect(observedTaskStatus(agent, sandboxFixture('pausing'))).toBe('pausing');
  expect(observedTaskStatus(agent, sandboxFixture('paused'))).toBe('paused');
  expect(observedTaskStatus(agent, sandboxFixture('active'))).toBe('working');
});

it('gives Ready to start and Turn ended distinct static dot tones', () => {
  render(
    <>
      {taskStateMeta('not_started')}
      {taskStateMeta('completed')}
      {taskStateMeta('working')}
    </>,
  );
  expect(screen.getByText('Ready to start')).toHaveAttribute('data-tone', 'ready');
  expect(screen.getByText('Turn ended')).toHaveAttribute('data-tone', 'completed');
  expect(screen.getByText('Ready to start').querySelector('[aria-hidden]')).toHaveAttribute(
    'data-tone',
    'ready',
  );
  expect(screen.getByText('Turn ended').querySelector('[aria-hidden]')).toHaveAttribute(
    'data-tone',
    'completed',
  );
  expect(screen.getByText('Working')).toHaveAttribute('data-tone', 'active');
});
it('keeps stale task observations muted without a status dot', () => {
  render(
    <>
      {taskStateMeta('not_started', true)}
      {taskStateMeta('completed', true)}
    </>,
  );
  for (const label of ['Ready to start', 'Turn ended']) {
    expect(screen.getByText(label)).toHaveAttribute('data-tone', 'muted');
    expect(screen.getByText(label).querySelector('[aria-hidden]')).toBeNull();
  }
});
