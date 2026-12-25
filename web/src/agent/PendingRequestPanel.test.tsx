import { fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { AgentCommandNotices, AgentSurfaceIssue } from './AgentSurfaceStates';
import { PendingRequestPanel } from './PendingRequestPanel';
import { StopRecoveryPanel } from './StopRecoveryPanel';

const controller = {
  inputAvailability: { allowed: true },
  recoverPending: vi.fn().mockResolvedValue(undefined),
};
afterEach(() => vi.restoreAllMocks());

it('removes the history notice as soon as the conversation is ready', () => {
  const view = render(
    <AgentSurfaceIssue issue="Loading history" historyIncomplete onDismiss={vi.fn()} />,
  );
  expect(screen.getByText('Loading history')).toBeVisible();
  view.rerender(<AgentSurfaceIssue historyIncomplete={false} onDismiss={vi.fn()} />);
  expect(screen.queryByText('Loading history')).not.toBeInTheDocument();
});

it.each([
  { unavailable: true, starting: false, allowed: true, pending: undefined },
  { unavailable: false, starting: true, allowed: false, pending: undefined },
  { unavailable: false, starting: false, allowed: true, pending: 'approval' as const },
])('preserves recovery admission %#', (state) => {
  render(
    <PendingRequestPanel
      controller={{
        ...controller,
        pending: state.pending,
        inputAvailability: { allowed: state.allowed },
      }}
      unavailable={state.unavailable}
      starting={state.starting}
    />,
  );
  expect(screen.getByRole('button', { name: 'Recover pending request' })).toBeDisabled();
});

it('only calls existing recovery on explicit input and does not pass a replacement body', () => {
  const recoverPending = vi.fn();
  render(
    <PendingRequestPanel
      controller={{ ...controller, recoverPending }}
      unavailable={false}
      starting={false}
    />,
  );
  expect(recoverPending).not.toHaveBeenCalled();
  const panel = screen.getByRole('region', { name: 'Pending request' });
  expect(panel.querySelector('.agent-mascot__poster')).toHaveAttribute(
    'src',
    expect.stringContaining('/idea/poster-'),
  );
  expect(panel.querySelector('.agent-mascot__poster')).toHaveAttribute('width', '48');
  expect(panel.querySelector('.agent-mascot__artwork')).toHaveAttribute('aria-hidden', 'true');
  expect(panel.querySelector('.agent-mascot__sprite')).toBeNull();
  expect(
    screen.getByText('This doesn’t mean it failed. Recovery may send the same request again.'),
  ).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Recover pending request' }));
  expect(recoverPending).toHaveBeenCalledExactlyOnceWith();
});

it('uses the pending panel instead of the generic incomplete-operation error for an unknown result', () => {
  const { rerender } = render(
    <AgentSurfaceIssue
      issue="The Agent operation did not complete."
      unconfirmed
      historyIncomplete={false}
      onDismiss={vi.fn()}
    />,
  );
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  rerender(
    <AgentSurfaceIssue
      issue="Access denied"
      unconfirmed
      historyIncomplete={false}
      onDismiss={vi.fn()}
    />,
  );
  expect(screen.getByRole('alert')).toHaveTextContent('Access denied');
});

it('shows recovery only after the initial matching Stop becomes uncertain', () => {
  const held = {
    inputAvailability: { allowed: true },
    pendingControl: true,
    pending: 'interrupt' as const,
  };
  const { rerender } = render(
    <AgentCommandNotices
      controller={held}
      stop={{ phase: 'sending', withMessage: false }}
      starting={false}
      unavailable={false}
    />,
  );
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  rerender(
    <AgentCommandNotices
      controller={{ ...held, pending: 'approval' }}
      starting={false}
      unavailable={false}
    />,
  );
  expect(screen.getByRole('alert')).toHaveTextContent('We can’t confirm this response action');
  rerender(
    <AgentCommandNotices
      controller={{ ...held, pending: undefined }}
      stop={{ phase: 'needs_recovery', withMessage: false, action: 'retry' }}
      starting={false}
      unavailable={false}
    />,
  );
  expect(screen.getByRole('button', { name: 'Try stopping again' })).toBeEnabled();
});

it.each([
  ['check', 'Check status'],
  ['retry', 'Try stopping again'],
] as const)('performs the %s step that its button names', (action, name) => {
  const continueStop = vi.fn(async () => {});
  render(
    <StopRecoveryPanel
      stop={{ phase: 'needs_recovery', withMessage: false, action }}
      disabled={false}
      onContinue={continueStop}
    />,
  );
  fireEvent.click(screen.getByRole('button', { name }));
  expect(continueStop).toHaveBeenCalledExactlyOnceWith(action);
});
