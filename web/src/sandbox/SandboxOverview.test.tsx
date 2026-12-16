import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import type { WorkspaceDetail } from '../api/types';
import type { TreePermissions } from '../shell/Tree';
import type { SkillSummary } from '../agent/SkillsSettings';
import { sandboxFixture, workspaceFixture } from '../test/hierarchy';
import { SandboxOverview } from './SandboxOverview';

const permissions: TreePermissions = {
  createWorkspace: false,
  createAgent: false,
  pauseSandbox: false,
  deleteSandbox: false,
  removeWorkspace: false,
  stopAgent: false,
  deleteAgent: false,
  exportHistory: false,
};

function renderOverview(
  workspace: WorkspaceDetail,
  onNavigate = vi.fn(),
  tools?: readonly string[],
  skills?: readonly (SkillSummary | undefined)[],
) {
  const onSelect = vi.fn();
  render(
    <SandboxOverview
      sandbox={{ ...sandboxFixture(), workspaces: [workspace], nyxidServices: tools }}
      contents={{ agents: [], workspaces: [workspace], failed: false }}
      skillSummaries={skills}
      permissions={permissions}
      onAction={vi.fn()}
      onRetry={vi.fn()}
      onSelect={onSelect}
      onNavigate={onNavigate}
    />,
  );
  return onSelect;
}

it('combines reported empty tools and skills and opens the Tools & Skills tab', async () => {
  const onSelect = renderOverview(workspaceFixture(), vi.fn(), [], []);
  const summary = within(screen.getByRole('region', { name: 'Tools & Skills' }));
  expect(summary.getByText('No tools or skills yet')).toBeVisible();
  expect(summary.getAllByRole('button')).toHaveLength(1);
  await userEvent.click(summary.getByRole('button', { name: 'Open Tools & Skills' }));
  expect(onSelect).toHaveBeenCalledWith('tools');
});

it('combines two unreported states without presenting an empty result', () => {
  renderOverview(workspaceFixture(), vi.fn(), undefined, ['unavailable']);
  const summary = within(screen.getByRole('region', { name: 'Tools & Skills' }));
  expect(summary.getByText('Tools and skills not reported')).toBeVisible();
  expect(summary.queryByRole('button')).toBeNull();
});

it.each([
  {
    tools: [],
    skills: ['unavailable'] as const,
    titles: ['No connected tools', 'Installed skills not reported'],
  },
  { tools: undefined, skills: [], titles: ['Connected tools not reported', 'No skills installed'] },
])('keeps distinct tools and skills states visible ($titles)', ({ tools, skills, titles }) => {
  renderOverview(workspaceFixture(), vi.fn(), tools, skills);
  const summary = within(screen.getByRole('region', { name: 'Tools & Skills' }));
  for (const title of titles) expect(summary.getByText(title)).toBeVisible();
});

it('reserves the Skills row while its first reading is pending', () => {
  renderOverview(workspaceFixture(), vi.fn(), [], [undefined]);
  const summary = within(screen.getByRole('region', { name: 'Tools & Skills' }));
  expect(summary.getByText('No connected tools')).toBeVisible();
  expect(summary.getByRole('status', { name: 'Loading skills' })).toBeVisible();
  expect(summary.queryByText('Checking skills…')).toBeNull();
  expect(summary.queryByText('No tools or skills yet')).toBeNull();
});

it('keeps the full task title on the keyboard-accessible route', async () => {
  const user = userEvent.setup();
  const workspace = workspaceFixture();
  const task = workspace.agents[0]!;
  const title = 'Review the complete deployment plan before the scheduled maintenance window';
  const onNavigate = vi.fn();
  renderOverview({ ...workspace, agents: [{ ...task, ownerTitle: title }] }, onNavigate);

  const link = screen.getByRole('link', { name: title });
  await user.tab();
  expect(link).toHaveFocus();
  await user.keyboard('{Enter}');
  expect(onNavigate).toHaveBeenCalledWith({ kind: 'agent', agentId: task.id });
});

it('shows the empty state when a workspace still lists a deleted task', () => {
  renderOverview(workspaceFixture('deleted'));

  expect(screen.getByText('No tasks yet')).toBeVisible();
  expect(screen.getByText('Tasks started in this environment will appear here.')).toBeVisible();
  expect(screen.queryByRole('link', { name: 'Agent one' })).not.toBeInTheDocument();
});

it('keeps Tasks pending when the retained empty list predates a new Workspace', () => {
  render(
    <SandboxOverview
      sandbox={sandboxFixture()}
      contents={{ agents: [], workspaces: [], failed: false }}
      permissions={permissions}
      onAction={vi.fn()}
      onRetry={vi.fn()}
      onSelect={vi.fn()}
      onNavigate={vi.fn()}
    />,
  );

  const tasks = within(screen.getByRole('region', { name: 'Tasks' }));
  expect(tasks.getByRole('status', { name: 'Loading tasks' })).toBeVisible();
  expect(tasks.queryByText('No tasks yet')).not.toBeInTheDocument();
  expect(tasks.queryByText('0 in this environment')).not.toBeInTheDocument();
});

it('explains that the task list is unavailable after a total read failure', async () => {
  const onRetry = vi.fn();
  render(
    <SandboxOverview
      sandbox={sandboxFixture()}
      contents={{ agents: [], workspaces: [], failed: true }}
      permissions={permissions}
      onAction={vi.fn()}
      onRetry={onRetry}
      onSelect={vi.fn()}
      onNavigate={vi.fn()}
    />,
  );

  const tasks = within(screen.getByRole('region', { name: 'Tasks' }));
  expect(tasks.getByText('Tasks not reported')).toBeVisible();
  expect(tasks.getByText('A current task list is unavailable.')).toBeVisible();
  expect(tasks.queryByText('No tasks yet')).not.toBeInTheDocument();
  expect(tasks.queryByText('0 in this environment')).not.toBeInTheDocument();
  await userEvent.click(tasks.getByRole('button', { name: 'Try again' }));
  expect(onRetry).toHaveBeenCalledOnce();
});

it.each([
  ['/home/cma/project', '/home/cma/project'],
  ['/home/cma/ac12ac12ac12ac12ac12ac12ac12ac12', 'chrono-bot'],
  ['Workspace path could not be loaded', 'chrono-bot'],
])('uses safe Workspace information in the Machine summary (%s)', (path, label) => {
  renderOverview({ ...workspaceFixture(), path });

  const machine = screen.getByText(/^Software version/);
  expect(machine).toHaveTextContent(label);
  if (path !== label) expect(machine).not.toHaveTextContent(path);
});

it('previews five tasks and lets the user expand and collapse the list', async () => {
  const user = userEvent.setup();
  const workspace = workspaceFixture();
  const task = workspace.agents[0]!;
  const agents = Array.from({ length: 6 }, (_, index) => ({
    ...task,
    id: `fixture-agent-${index + 1}`,
    title: `Fixture task ${index + 1}`,
  }));
  renderOverview({ ...workspace, agents, agentCount: agents.length });

  expect(screen.getAllByRole('link', { name: /^Fixture task / })).toHaveLength(5);
  expect(screen.queryByRole('link', { name: 'Fixture task 6' })).not.toBeInTheDocument();

  await user.click(screen.getByRole('button', { name: 'View all tasks' }));
  expect(screen.getByRole('link', { name: 'Fixture task 6' })).toBeVisible();

  await user.click(screen.getByRole('button', { name: 'Show fewer tasks' }));
  expect(screen.getAllByRole('link', { name: /^Fixture task / })).toHaveLength(5);
  expect(screen.queryByRole('link', { name: 'Fixture task 6' })).not.toBeInTheDocument();
});
