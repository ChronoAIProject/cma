import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { AgentCommandNotices, AgentSurfaceIssue } from './AgentSurfaceStates';
import { PendingRequestPanel } from './PendingRequestPanel';
import { StopRecoveryPanel } from './StopRecoveryPanel';

const message = 'Keep this exact message.\n包含原始文本';
const controller = {
  pendingMessage: message,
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
  { unavailable: false, starting: false, allowed: true, pending: 'send' as const },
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

it('waits for the input cooldown without blocking a pending stop', () => {
  const { rerender } = render(
    <PendingRequestPanel
      controller={{ ...controller, inputCoolingDown: true }}
      unavailable={false}
      starting={false}
    />,
  );
  expect(screen.getByRole('button', { name: 'Recover pending request' })).toBeDisabled();
  rerender(
    <PendingRequestPanel
      controller={{ ...controller, inputCoolingDown: true, pendingControl: true }}
      unavailable={false}
      starting={false}
    />,
  );
  expect(screen.getByRole('button', { name: 'Recover pending request' })).toBeEnabled();
});

it('keeps message receipt checking separate from pending control recovery', () => {
  const { rerender } = render(
    <PendingRequestPanel
      controller={{ ...controller, checkingInputReceipt: true }}
      unavailable={false}
      starting={false}
    />,
  );
  expect(screen.queryByRole('button', { name: 'Recover pending request' })).not.toBeInTheDocument();
  rerender(
    <PendingRequestPanel
      controller={{ ...controller, checkingInputReceipt: true, pendingControl: true }}
      unavailable={false}
      starting={false}
    />,
  );
  expect(screen.getByRole('button', { name: 'Recover pending request' })).toBeEnabled();
});

it('copies the original message only after a click and reports success after completion', async () => {
  let finish!: () => void;
  const writeText = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );
  vi.stubGlobal('navigator', { clipboard: { writeText } });
  try {
    render(<PendingRequestPanel controller={controller} unavailable={false} starting={false} />);
    expect(writeText).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Copy message' }));
    expect(writeText).toHaveBeenCalledExactlyOnceWith(message);
    expect(screen.queryByText('Message copied.')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Copy message' })).toBeDisabled();
    finish();
    expect(await screen.findByText('Message copied.')).toBeVisible();
  } finally {
    vi.unstubAllGlobals();
  }
});

it('offers selectable original text when clipboard access fails', async () => {
  vi.stubGlobal('navigator', {});
  try {
    render(<PendingRequestPanel controller={controller} unavailable={false} starting={false} />);
    fireEvent.click(screen.getByRole('button', { name: 'Copy message' }));
    await waitFor(() =>
      expect(screen.getByRole('textbox', { name: 'Message to copy' })).toHaveValue(message),
    );
    expect(screen.queryByText('Message copied.')).not.toBeInTheDocument();
    expect(screen.getByRole('textbox', { name: 'Message to copy' })).toHaveAttribute('readonly');
  } finally {
    vi.unstubAllGlobals();
  }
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

it('keeps an interrupting send quiet until it needs help and retries the original action', () => {
  const recoverPending = vi.fn();
  const held = {
    inputAvailability: { allowed: true },
    pendingControl: true,
    pendingInterruption: true,
    recoverPending,
  };
  const { rerender } = render(
    <AgentCommandNotices
      controller={{ ...held, pending: 'send' }}
      starting={false}
      unavailable={false}
    />,
  );
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  rerender(<AgentCommandNotices controller={held} starting={false} unavailable={false} />);
  expect(screen.getByRole('alert')).toHaveTextContent('Your draft is saved');
  expect(screen.queryByText(/recover pending request/i)).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
  expect(recoverPending).toHaveBeenCalledOnce();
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
