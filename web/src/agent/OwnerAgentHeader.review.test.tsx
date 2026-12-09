import userEvent from '@testing-library/user-event';
import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { AgentStatus } from '../api/types';
import { CmaClientProvider } from '../api/context';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { OwnerAgentHeader } from './OwnerAgentHeader';
it('preserves owner, unsupported-client and busy reasons for the restored menu actions', () => {
  const client = agentClient({
    readAgentPreferences: vi.fn(),
    updateAgentPreferences: vi.fn(),
    readAgentSkills: vi.fn(),
    installAgentSkill: vi.fn(),
  });
  const draw = (readOnly: boolean, busy: boolean, actionsBusy = false, supported = true) => (
    <CmaClientProvider client={supported ? client : agentClient()}>
      <OwnerAgentHeader
        detail={AGENT_DETAIL}
        readOnly={readOnly}
        busy={busy}
        actionsBusy={actionsBusy}
        title="Task"
        status="ready"
        breadcrumb={[]}
        detailsOpen={false}
        onDetailsOpenChange={vi.fn()}
      />
    </CmaClientProvider>
  );
  const view = render(draw(false, true));
  fireEvent.click(screen.getByRole('button', { name: 'More Agent actions' }));
  expect(screen.getByRole('menuitem', { name: 'Rename' })).toHaveAttribute(
    'aria-disabled',
    'false',
  );
  expect(screen.getByRole('menuitem', { name: /^Update system prompt/ })).toHaveAccessibleName(
    expect.stringContaining('Wait until'),
  );
  view.rerender(draw(false, false, true));
  expect(screen.getByRole('menuitem', { name: /^Rename/ })).toHaveAttribute(
    'aria-disabled',
    'true',
  );
  expect(screen.getByRole('menuitem', { name: /^Update skills/ })).toHaveAttribute(
    'aria-disabled',
    'true',
  );
  view.rerender(draw(true, false));
  expect(screen.getByRole('menuitem', { name: /^Update skills/ })).toHaveAccessibleName(
    expect.stringContaining('Only the task owner'),
  );
  view.rerender(draw(false, false, false, false));
  expect(screen.getByRole('menuitem', { name: /^Update system prompt/ })).toHaveAccessibleName(
    expect.stringContaining('unsupported by this client'),
  );
});

it('keeps focus as configuration restrictions change and explains each reported cause', async () => {
  const readAgentPreferences = vi.fn(async () => ({
    revision: 1,
    system_prompt: '',
    prompt_pending: false,
    prompt_supported: true,
  }));
  const updateAgentPreferences = vi.fn();
  const client = agentClient({
    readAgentPreferences,
    updateAgentPreferences,
    readAgentSkills: vi.fn(),
    installAgentSkill: vi.fn(),
  });
  const draw = (status: AgentStatus, requestPending = false, historyIncomplete = false) => (
    <CmaClientProvider client={client}>
      <OwnerAgentHeader
        detail={{
          ...AGENT_DETAIL,
          status,
          sandbox: { ...AGENT_DETAIL.sandbox, status: status === 'paused' ? 'paused' : 'active' },
        }}
        readOnly={false}
        requestPending={requestPending}
        historyIncomplete={historyIncomplete}
        title="Task"
        status={status}
        breadcrumb={[]}
        detailsOpen={false}
        onDetailsOpenChange={vi.fn()}
      />
    </CmaClientProvider>
  );
  const view = render(draw('paused'));
  const user = userEvent.setup();
  const more = screen.getByRole('button', { name: 'More Agent actions' });
  more.focus();
  await user.keyboard('{Enter}{ArrowDown}');
  const prompt = screen.getByRole('menuitem', { name: /^Update system prompt/ });
  const skills = screen.getByRole('menuitem', { name: /^Update skills/ });
  for (const [status, pending, history, reason] of [
    ['paused', true, true, 'The Sandbox is paused. Resume it before updating Agent settings.'],
    ['ready', true, false, 'Wait for the current request to be confirmed.'],
    ['ready', false, true, 'Wait for conversation history to sync before updating settings.'],
    ['working', false, false, 'Wait for the active turn to finish.'],
    ['waiting_approval', false, false, 'Resolve the pending approval before updating settings.'],
    ['stopped', false, false, 'Agent status is Stopped. Updates require a Ready Agent.'],
  ] as const) {
    view.rerender(draw(status, pending, history));
    expect(prompt).toHaveFocus();
    expect(prompt).toHaveAccessibleName(expect.stringContaining(reason));
    expect(skills).toHaveAccessibleName(expect.stringContaining(reason));
    expect(prompt).toHaveAttribute('aria-disabled', 'true');
    await user.keyboard('{Enter}');
    expect(prompt).toHaveFocus();
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  }
  await user.keyboard('{Escape}');
  expect(more).toHaveFocus();
  expect(readAgentPreferences).not.toHaveBeenCalled();
  expect(updateAgentPreferences).not.toHaveBeenCalled();
});
