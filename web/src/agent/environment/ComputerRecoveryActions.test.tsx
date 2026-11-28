import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import type { ComponentProps } from 'react';
import { describe, expect, it, vi } from 'vitest';
import type { AgentEnvironment } from '@cma/client';
import { ComputerRecoveryActions } from './ComputerRecoveryActions';

const plan = {
  schema_revision: 1,
  agent_id: 'test-agent',
  binding: 'binding',
  subject_scope: 'owner',
  permission_revision: 0,
  task_policy_revision: 'policy',
  runtime_incarnation: 'runtime',
  observed_at: '2026-06-01T12:00:00Z',
  revalidate_at: null,
  access_revalidate_at: null,
  screen: 'unknown',
  control: 'unavailable',
  enable: 'unknown',
  actions: (['recheck', 'manual_review'] as const).map((kind) => ({
    kind,
    entry: [],
    required_authority: '',
    effects: '',
    completion_check: '',
  })),
} satisfies NonNullable<AgentEnvironment['recovery']>;

function setup(overrides: Partial<ComponentProps<typeof ComputerRecoveryActions>> = {}) {
  const prepare = vi.fn(() => true);
  const returnToConversation = vi.fn();
  const environment = vi.fn().mockResolvedValue({ agent_id: plan.agent_id, recovery: plan });
  const check = vi.fn();
  const props = {
    plan,
    browserMounted: false,
    controlAvailable: false,
    files: {
      environment,
      read: vi.fn(),
      list: vi.fn(),
      write: vi.fn(),
      remove: vi.fn(),
      download: vi.fn(),
    },
    onPrepare: prepare,
    onReturn: returnToConversation,
    onCheckAgain: check,
    refreshing: false,
    ...overrides,
  };
  const view = render(<ComputerRecoveryActions {...props} />);
  return { environment, prepare, returnToConversation, check, view, props };
}

const choose = () => fireEvent.click(screen.getByRole('button', { name: 'Use my own browser' }));
const agree = () =>
  fireEvent.click(screen.getByRole('button', { name: 'Agree and prepare results' }));

describe('Browser recovery', () => {
  it('checks pending availability once and prepares the original draft only by explicit choice', async () => {
    const { prepare, environment, returnToConversation, check } = setup();
    fireEvent.click(screen.getByRole('button', { name: 'Check again' }));
    expect(check).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole('button', { name: /enable browser|take control/i })).toBeNull();
    choose();
    expect(prepare).not.toHaveBeenCalled();
    agree();
    agree();
    await waitFor(() => expect(returnToConversation).toHaveBeenCalledTimes(1));
    expect(environment).toHaveBeenCalledTimes(1);
    expect(prepare).toHaveBeenCalledExactlyOnceWith(
      expect.stringContaining('I agree to use my own browser'),
      expect.any(Function),
    );
  });

  it('leaves the original draft alone when the user chooses to keep waiting', () => {
    const { environment, prepare } = setup();
    choose();
    fireEvent.click(screen.getByRole('button', { name: 'Keep waiting for CMA browser' }));
    expect(environment).not.toHaveBeenCalled();
    expect(prepare).not.toHaveBeenCalled();
  });

  it('rejects a changed binding and offers a template when the draft already exists', async () => {
    const { environment, prepare, returnToConversation } = setup();
    environment.mockResolvedValueOnce({
      agent_id: plan.agent_id,
      recovery: { ...plan, binding: 'new' },
    });
    choose();
    agree();
    await screen.findByText('Sending access could not be confirmed.');
    expect(prepare).not.toHaveBeenCalled();
    prepare.mockReturnValueOnce(false);
    agree();
    await screen.findByText(/The draft could not be prepared/);
    expect(returnToConversation).not.toHaveBeenCalled();
  });

  it('leaves a shared viewer without a manual send action', () => {
    setup({ plan: { ...plan, subject_scope: 'viewer' } });
    expect(screen.queryByRole('button', { name: 'Use my own browser' })).toBeNull();
  });
});
