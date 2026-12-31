import { fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import type { ToolCall } from './model';
import { conversationFromTranscript, foldAgentEvent } from './conversation';
import type { AgentEvent } from '../api/types';
import { ActivityToolRows, ToolCallGroup, ToolCallRow } from './ToolCallRows';
import type { ToolGroup } from './timeline';
import { AgentComputerObservation } from './environment/observation';
import { ComputerContext } from './environment/context';
import { toolGroupSummary } from './toolSummary';
import { PlanCard } from './PlanCard';
import { MessageStream } from './MessageStream';

const call = (id: string, status: string, extra: Partial<ToolCall> = {}): ToolCall => ({
  id,
  runId: '1',
  title: `Call ${id}`,
  kind: 'execute',
  status,
  ...extra,
});
const group = (items: readonly ToolCall[]): ToolGroup => ({
  kind: 'tools',
  id: `tools:${items[0]!.id}`,
  items,
  failed: items.some((tool) => tool.status === 'failed'),
});

describe('ToolCallRow', () => {
  it.each([
    ['completed', undefined, 'Completed', 'neutral'],
    ['failed', undefined, 'Failed', 'error'],
    ['in_progress', '1', 'In progress', 'ongoing'],
    ['in_progress', undefined, 'Outcome not reported (last status: in_progress)', 'neutral'],
    ['cancelled', undefined, 'Cancelled', 'neutral'],
  ])('pairs a visible outcome with its status dot: %s', (status, activeRunId, label, dot) => {
    render(<ToolCallRow tool={call('a', status)} activeRunId={activeRunId} />);
    fireEvent.click(screen.getByRole('button', { name: /Ran 1 command/ }));
    const row = screen.getByRole('article', { name: 'Tool call: Call a' });
    expect(within(row).getByRole('img', { name: label })).toHaveTextContent(label);
    expect(row.querySelector('.statedot')).toHaveAttribute('data-state', dot);
    expect(row).not.toHaveTextContent('execute');
    expect(within(row).queryByTitle('Recorded tool interval')).not.toBeInTheDocument();
  });

  it('mounts no command output until a step opens and keeps it open on settlement', () => {
    const stdout = 'old data '.repeat(300) + 'latest';
    const tool = call('a', 'in_progress', { output: { text: stdout, truncated: true } });
    const view = render(<ActivityToolRows tools={[tool]} activeRunId="1" />);
    expect(screen.queryByLabelText('Recorded output')).not.toBeInTheDocument();
    expect(screen.queryByText('Call a')).not.toBeInTheDocument();
    const details = screen.getByRole('button', { name: 'Command 1 Running' });
    expect(details).toHaveAttribute('aria-expanded', 'false');
    fireEvent.click(details);
    expect(screen.getByLabelText('Recorded output').textContent).toBe(stdout);
    view.rerender(<ActivityToolRows tools={[{ ...tool, status: 'failed' }]} />);
    expect(screen.getByRole('button', { name: 'Command 1 Failed' })).toBe(details);
    expect(details).toHaveAttribute('aria-expanded', 'true');
    expect(screen.getByLabelText('Recorded output').textContent).toBe(stdout);
  });

  it('keeps a long command in the dialog body', () => {
    const title = `Check ${'example '.repeat(300)}output`;
    render(<ToolCallRow tool={call('a', 'completed', { title })} />);
    fireEvent.click(screen.getByRole('button', { name: 'Ran 1 command' }));
    fireEvent.click(screen.getByRole('button', { name: /^Check example/ }));
    const dialog = screen.getByRole('dialog', { name: 'Tool details' });
    expect(within(dialog).getByRole('heading')).toHaveTextContent(/^Tool details$/);
    expect(within(dialog).getByText(title, { selector: 'pre' })).toBeVisible();
  });

  it('expands the entire literal and recorded diff, keeping output bounds visible', () => {
    render(
      <ToolCallRow
        tool={call('a', 'completed', {
          kind: 'edit',
          title: 'app.js',
          detail: '/home/cma/game/app.js',
          output: { text: '-old\n+new', truncated: true },
        })}
      />,
    );
    fireEvent.click(screen.getByRole('button', { name: 'Edited app.js' }));
    fireEvent.click(within(screen.getByRole('article')).getByRole('button', { name: /app.js/ }));
    const dialog = screen.getByRole('dialog', { name: 'Tool details' });
    expect(within(dialog).getByText('/home/cma/game/app.js')).toBeVisible();
    expect(within(dialog).getByText('-old')).toHaveAttribute('data-change', 'removed');
    expect(within(dialog).getByText('+new')).toHaveAttribute('data-change', 'added');
    expect(within(dialog).getByText('Output truncated')).toBeVisible();
  });

  it('jumps to Operations without expanding or collapsing the command', () => {
    const open = vi.fn();
    const computer = new AgentComputerObservation({ client: {}, subject: 'owner' }, open);
    render(
      <ComputerContext value={computer}>
        <ToolCallRow tool={call('a', 'completed')} />
      </ComputerContext>,
    );
    fireEvent.click(screen.getByRole('button', { name: 'Ran 1 command' }));
    const command = screen.getByRole('button', { name: /Call a/ });
    const opener = screen.getByRole('button', { name: 'View in Operations' });
    fireEvent.click(opener);
    expect(command).toHaveAttribute('aria-haspopup', 'dialog');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(computer.terminalSnapshot()?.id).toBe('a');
    expect(open).toHaveBeenCalledExactlyOnceWith(opener);
    expect(screen.getByRole('button', { name: 'Ran 1 command' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
  });
});

it('keeps an inspected command focused while an earlier command settles and a plan disappears', async () => {
  const actor = userEvent.setup();
  const base = conversationFromTranscript({ agentId: 'agent', throughSeq: 0, turns: [] });
  const first = call('first', 'in_progress', { order: 1 });
  const second = call('second', 'completed', {
    order: 3,
    output: { text: 'Second command result', truncated: false },
  });
  const plan = {
    id: 'plan',
    runId: '1',
    order: 2,
    entries: [{ title: 'Check the examples', status: 'in_progress' }],
  };
  const draw = (updated: boolean) => (
    <MessageStream
      conversation={{
        ...base,
        activeRunId: '1',
        plans: updated ? [] : [plan],
        toolCalls: [updated ? { ...first, status: 'failed' } : first, second],
      }}
      onApproval={vi.fn()}
    />
  );
  const view = render(draw(false));
  expect(screen.getByRole('region', { name: 'Plan' })).toBeVisible();
  const trigger = screen.getByRole('button', { name: 'View activity' });
  await actor.click(trigger);
  const dialog = screen.getByRole('dialog', { name: 'Activity' });
  const step = within(dialog).getByRole('button', { name: /Command 2/ });
  await actor.click(step);
  view.rerender(draw(true));
  expect(screen.getByRole('dialog', { name: 'Activity' })).toBe(dialog);
  expect(within(dialog).getByRole('button', { name: /Command 1 Failed/ })).toBeVisible();
  expect(within(dialog).getByLabelText('Recorded output')).toHaveTextContent(
    'Second command result',
  );
  expect(step).toHaveFocus();
  await actor.keyboard('{Escape}');
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  expect(trigger).toHaveFocus();
});

describe('ToolCallGroup', () => {
  it('keeps command results inside their rows beside the same open plan', async () => {
    const actor = userEvent.setup();
    const startedAt = '2026-11-05T14:33:00.000Z';
    const finishedAt = '2026-11-05T14:33:01.200Z';
    const first = call('a', 'completed', { startedAt, finishedAt });
    const second = call('b', 'in_progress', { startedAt, finishedAt });
    const plan = {
      id: 'plan',
      entries: [
        { title: 'Choose an example', status: 'completed' },
        { title: 'Check the example', status: 'in_progress' },
      ],
    };
    const draw = (tool: ToolCall) => (
      <>
        <p>Check two examples</p>
        <ToolCallGroup group={group([first, tool])} activeRunId="1" />
        <PlanCard plan={plan} />
      </>
    );
    const { rerender } = render(draw(second));
    const toggle = screen.getByRole('button', { name: /2 commands/i });
    expect(toggle).toHaveAccessibleName(/1\.2s · 1\/2 timed/);
    fireEvent.click(toggle);
    const originalPlan = screen.getByRole('region', { name: 'Plan' });
    const progress = within(originalPlan).getByRole('progressbar');
    const row = screen.getByRole('article', { name: 'Tool call: Call b' });
    const details = within(row).getByRole('button', { name: /Call b/ });
    details.focus();

    const output = { text: 'Example output\n'.repeat(250), truncated: false };
    rerender(draw({ ...second, output }));
    expect(row).not.toHaveTextContent('Example output');
    expect(details).toHaveFocus();

    rerender(draw({ ...second, status: 'failed', output, exitCode: 7 }));
    expect(row).not.toHaveTextContent('Example output');
    expect(within(row).getByRole('img', { name: 'Failed' })).toBeVisible();
    expect(details).toHaveFocus();
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(screen.getByRole('region', { name: 'Plan' })).toBe(originalPlan);
    expect(progress).toHaveAttribute('aria-valuenow', '1');
    expect(within(originalPlan).getByRole('button', { name: 'Hide plan' })).toBeVisible();
    expect(within(originalPlan).getByText('Current step 2: Check the example')).toBeVisible();

    await actor.keyboard('{Enter}');
    const dialog = screen.getByRole('dialog', { name: 'Tool details' });
    expect(within(dialog).getByText('Exit code 7')).toBeVisible();
    expect(within(dialog).getByLabelText('Recorded output')).toHaveTextContent('Example output');
    await actor.keyboard('{Escape}');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(details).toHaveFocus();
  });

  it('starts collapsed, including current failures, and retains the explicit reader choice', () => {
    const { rerender } = render(
      <ToolCallGroup group={group([call('a', 'completed'), call('b', 'completed')])} />,
    );
    const toggle = screen.getByRole('button', { name: 'Ran 2 commands' });
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByRole('article')).not.toBeInTheDocument();
    rerender(
      <ToolCallGroup
        group={group([call('a', 'completed'), call('b', 'failed')])}
        activeRunId="1"
      />,
    );
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    expect(toggle).toHaveAccessibleName('Ran 2 commands · 1 failed');
    fireEvent.click(toggle);
    const rows = document.getElementById(toggle.getAttribute('aria-controls')!)!;
    expect(within(rows).getAllByRole('article')).toHaveLength(2);
    rerender(<ToolCallGroup group={group([call('a', 'completed'), call('b', 'failed')])} />);
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    fireEvent.click(toggle);
    expect(toggle).not.toHaveAttribute('aria-controls');
  });

  it('keeps command names after sparse failure updates and accepts a recorded replacement title', () => {
    const appendedAt = '2026-11-05T14:33:00.000Z';
    const calls = [
      { id: 'a', title: 'Run tests', status: 'failed', update: '' },
      { id: 'b', title: 'Check formatting', status: 'failed', update: '   ' },
      { id: 'c', title: 'Read lockfile', status: 'completed', update: 'Verify lockfile' },
    ];
    const history: AgentEvent[] = calls.flatMap((entry, index) => [
      {
        seq: index * 2 + 1,
        appendedAt,
        kind: {
          type: 'tool_call_started',
          call_id: entry.id,
          kind: 'execute',
          title: entry.title,
          status: 'running',
        },
      },
      {
        seq: index * 2 + 2,
        appendedAt,
        kind: {
          type: 'tool_call_updated',
          call_id: entry.id,
          title: entry.update,
          status: entry.status,
        },
      },
    ]);
    const state = history.reduce(
      foldAgentEvent,
      conversationFromTranscript({ agentId: 'agt_1', throughSeq: 0, turns: [] }),
    );
    render(<ToolCallGroup group={group(state.toolCalls)} />);
    fireEvent.click(screen.getByRole('button', { name: /Ran 3 commands/ }));
    for (const name of ['Run tests', 'Check formatting', 'Verify lockfile']) {
      const row = screen.getByRole('article', { name: `Tool call: ${name}` });
      expect(within(row).getByRole('button', { name: new RegExp(name) })).toBeVisible();
    }
  });

  it('names a command card when the transcript has no title', () => {
    render(<ToolCallRow tool={call('legacy', 'failed', { title: ' ' })} />);
    fireEvent.click(screen.getByRole('button', { name: /Ran 1 command/ }));
    const row = screen.getByRole('article', { name: 'Tool call: Command' });
    expect(within(row).getByRole('button', { name: /^Command/ })).toBeVisible();
  });

  it('summarizes commands, reads and edits with only valid recorded durations', () => {
    const timed = { startedAt: '2026-11-05T14:33:00.000Z', finishedAt: '2026-11-05T14:33:00.550Z' };
    const tools = [
      call('1', 'completed', timed),
      call('2', 'completed', timed),
      call('3', 'completed', { ...timed, kind: 'read' }),
      call('4', 'completed', { ...timed, kind: 'read' }),
    ];
    expect(toolGroupSummary(tools)).toBe('Ran 2 commands · Read 2 files  2.2s');
    expect(
      toolGroupSummary([
        call('1', 'completed', { startedAt: 'invalid', finishedAt: timed.finishedAt }),
      ]),
    ).toBe('Ran 1 command');
    expect(
      toolGroupSummary([
        call('1', 'completed', { startedAt: timed.finishedAt, finishedAt: timed.startedAt }),
      ]),
    ).toBe('Ran 1 command');
    expect(
      toolGroupSummary([
        call('edit', 'completed', {
          kind: 'edit',
          title: 'app.js',
          output: {
            text: '--- app.js\n+++ app.js\n@@ -1 +1,2 @@\n-old\n+one\n+two',
            truncated: false,
          },
        }),
      ]),
    ).toBe('Edited app.js +2 −1');
  });
});

it('shows a concise failure while keeping the full recorded output behind row expansion', () => {
  const output =
    'exit code 7\n' + 'large earlier output\n'.repeat(500) + 'last one\nlast two\nlast three';
  render(
    <ToolCallRow
      tool={call('failure', 'failed', { output: { text: output, truncated: false } })}
    />,
  );
  fireEvent.click(screen.getByRole('button', { name: /Ran 1 command/ }));
  const row = screen.getByRole('article');
  expect(row).not.toHaveTextContent('large earlier output');
  expect(row).not.toHaveTextContent('Exit code 7');
  expect(row).not.toHaveTextContent('last three');
  fireEvent.click(within(row).getByRole('button', { name: /Call failure/ }));
  const dialog = screen.getByRole('dialog', { name: 'Tool details' });
  expect(dialog).toHaveTextContent('Exit code 7');
  expect(dialog).toHaveTextContent('last three');
  expect(within(dialog).getByLabelText('Recorded output')).toHaveTextContent(
    'large earlier output',
  );
});
