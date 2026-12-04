import { act, fireEvent, screen } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import type { AutoPausePreview, PauseIdleNow } from '@cma/client';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import { AutoPauseControls } from './AutoPauseControls';
import {
  AUTO_PAUSE_REFUSAL_COPY,
  UNKNOWN_AUTO_PAUSE_REFUSAL_COPY,
  describeAutoPauseRefusal,
} from './autoPauseRefusals';
import { operatorClient } from './testFixtures';

it('previews bounded pages and keeps prior counts when a read fails', async () => {
  const client = operatorClient();
  client.admin.previewAutoPause.mockResolvedValueOnce({
    candidates: 2,
    next: 'sbx_next',
    failed: 0,
  });
  client.admin.previewAutoPause.mockRejectedValueOnce(new Error('offline'));
  const user = userEvent.setup();
  render(<AutoPauseControls client={client} disabled={false} />);
  await user.click(screen.getByRole('button', { name: 'Preview idle Sandboxes' }));
  await screen.findByText('2 eligible Sandboxes in this preview batch.');
  await user.click(screen.getByRole('button', { name: 'Preview next batch' }));
  await screen.findByText(/operation could not be confirmed/);
  expect(screen.getByText('2 eligible Sandboxes in this preview batch.')).toBeInTheDocument();
  expect(client.admin.previewAutoPause).toHaveBeenLastCalledWith({
    limit: 25,
    cursor: 'sbx_next',
    signal: expect.any(AbortSignal),
  });
  expect(client.admin.pauseIdleNow).not.toHaveBeenCalled();
});

it('shows administrator-facing refusal copy for known and unknown reasons without raw tokens (#4956)', async () => {
  const client = operatorClient();
  client.admin.previewAutoPause.mockResolvedValueOnce({
    candidates: 0,
    refusals: [
      { sandbox_id: 'sbx_legacy', reason: 'legacy_log_expected_rows' },
      { sandbox_id: 'sbx_recent', reason: 'recent_agent_activity' },
      { sandbox_id: 'sbx_inactive', reason: 'sandbox_not_active' },
      { sandbox_id: 'sbx_unknown', reason: 'internal_unmapped_diagnostic' },
    ],
  });
  const user = userEvent.setup();
  render(<AutoPauseControls client={client} disabled={false} />);
  await user.click(screen.getByRole('button', { name: 'Preview idle Sandboxes' }));
  await screen.findByRole('list', { name: 'Sandbox preview refusals' });
  const [legacy, recent, inactive, unknown] = screen.getAllByRole('listitem');
  expect(legacy).toHaveTextContent(
    'sbx_legacy · Legacy log data prevents idle-state evaluation; review or migrate the Sandbox logs before retrying.',
  );
  expect(recent).toHaveTextContent(
    'sbx_recent · An Agent was active within the idle threshold; no operator action is needed.',
  );
  expect(inactive).toHaveTextContent(
    'sbx_inactive · Sandbox is not currently active; no operator action is needed.',
  );
  expect(unknown).toHaveTextContent(`sbx_unknown · ${UNKNOWN_AUTO_PAUSE_REFUSAL_COPY}`);
  expect(screen.queryByText(/legacy log expected rows/i)).not.toBeInTheDocument();
  expect(
    screen.queryByText(/internal_unmapped_diagnostic|internal unmapped diagnostic/i),
  ).toBeNull();
});

it('maps every known inactivity pause refusal code to readable prose without snake_case (#4956)', () => {
  for (const [code, message] of Object.entries(AUTO_PAUSE_REFUSAL_COPY)) {
    expect(describeAutoPauseRefusal(code)).toBe(message);
    expect(message).not.toMatch(/[a-z]+_[a-z]+/);
    expect(message.endsWith('.')).toBe(true);
  }
  expect(describeAutoPauseRefusal('completely_unknown_code')).toBe(UNKNOWN_AUTO_PAUSE_REFUSAL_COPY);
});

it('requires confirmation for each batch and retains an uncertain first-candidate cursor', async () => {
  const client = operatorClient();
  client.admin.pauseIdleNow.mockResolvedValueOnce({
    scheduled: 0,
    already_satisfied: 0,
    skipped: 0,
    failed: 1,
    next: '',
  });
  client.admin.pauseIdleNow.mockResolvedValueOnce({
    scheduled: 1,
    already_satisfied: 0,
    skipped: 0,
    failed: 0,
    next: null,
  });
  const user = userEvent.setup();
  render(<AutoPauseControls client={client} disabled={false} />);
  await user.click(screen.getByRole('button', { name: 'Pause idle now' }));
  expect(client.admin.pauseIdleNow).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Confirm pause batch' }));
  await screen.findByText(/Some outcomes could not be confirmed/);
  expect(client.admin.pauseIdleNow).toHaveBeenCalledTimes(1);
  await user.click(screen.getByRole('button', { name: 'Review unconfirmed batch' }));
  await user.click(screen.getByRole('button', { name: 'Confirm pause batch' }));
  await screen.findByText('1 scheduled, 0 already scheduled, 0 skipped in this batch.');
  expect(client.admin.pauseIdleNow).toHaveBeenLastCalledWith(true, { limit: 25, cursor: '' });
  expect(screen.queryByRole('button', { name: 'Pause next batch' })).not.toBeInTheDocument();
});

it('reports disabled policy and retains confirmation after a rejected write', async () => {
  const client = operatorClient();
  client.admin.previewAutoPause.mockResolvedValueOnce({ candidates: 0, enabled: false });
  client.admin.pauseIdleNow.mockRejectedValueOnce(new Error('offline'));
  const user = userEvent.setup();
  render(<AutoPauseControls client={client} disabled={false} />);
  await user.click(screen.getByRole('button', { name: 'Preview idle Sandboxes' }));
  await screen.findByText('Auto pause is disabled in saved settings.');
  await user.click(screen.getByRole('button', { name: 'Pause idle now' }));
  await user.click(screen.getByRole('button', { name: 'Confirm pause batch' }));
  await screen.findByText(/operation could not be confirmed/);
  expect(screen.getByRole('button', { name: 'Confirm pause batch' })).toBeEnabled();
  expect(client.admin.pauseIdleNow).toHaveBeenCalledTimes(1);
});

it('uses the saved policy result when auto pause is disabled after preview', async () => {
  const client = operatorClient();
  client.admin.previewAutoPause.mockResolvedValueOnce({ candidates: 2, enabled: true });
  client.admin.pauseIdleNow.mockResolvedValueOnce({
    enabled: false,
    scheduled: 0,
    already_satisfied: 0,
    skipped: 0,
    failed: 0,
    next: null,
  });
  const user = userEvent.setup();
  render(<AutoPauseControls client={client} disabled={false} />);
  await user.click(screen.getByRole('button', { name: 'Preview idle Sandboxes' }));
  await screen.findByText('2 eligible Sandboxes in this preview batch.');
  await user.click(screen.getByRole('button', { name: 'Pause idle now' }));
  expect(
    screen.getByText(/Active work, the idle threshold, and Always on exceptions are rechecked/),
  ).toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Confirm pause batch' }));
  await screen.findByText('Auto pause is disabled; no pauses were scheduled.');
  expect(client.admin.pauseIdleNow).toHaveBeenCalledExactlyOnceWith(true, {
    limit: 25,
    cursor: undefined,
  });
  expect(screen.queryByRole('button', { name: 'Confirm pause batch' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Pause next batch' })).not.toBeInTheDocument();
});

it('cancels without a write and prevents dispatch when controls become unavailable', async () => {
  const client = operatorClient();
  const user = userEvent.setup();
  const view = render(<AutoPauseControls client={client} disabled={false} />);
  await user.click(screen.getByRole('button', { name: 'Pause idle now' }));
  await user.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(screen.queryByRole('button', { name: 'Confirm pause batch' })).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Pause idle now' }));
  view.rerender(<AutoPauseControls client={client} disabled />);
  for (const name of ['Preview idle Sandboxes', 'Pause idle now', 'Confirm pause batch']) {
    const button = screen.getByRole('button', { name });
    expect(button).toBeDisabled();
    await user.click(button);
  }
  expect(client.admin.pauseIdleNow).not.toHaveBeenCalled();
  expect(client.admin.previewAutoPause).not.toHaveBeenCalled();
});

it('dispatches one confirmed batch while its outcome is pending', async () => {
  const client = operatorClient();
  let resolve!: (result: PauseIdleNow) => void;
  client.admin.pauseIdleNow.mockReturnValueOnce(
    new Promise((complete) => {
      resolve = complete;
    }),
  );
  const user = userEvent.setup();
  render(<AutoPauseControls client={client} disabled={false} />);
  await user.click(screen.getByRole('button', { name: 'Pause idle now' }));
  await user.dblClick(screen.getByRole('button', { name: 'Confirm pause batch' }));
  expect(client.admin.pauseIdleNow).toHaveBeenCalledTimes(1);
  expect(screen.getByRole('status')).toHaveTextContent('Checking this batch');
  expect(screen.getByRole('button', { name: 'Preview idle Sandboxes' })).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Cancel' })).toBeDisabled();
  await act(async () =>
    resolve({ scheduled: 1, already_satisfied: 1, skipped: 1, failed: 0, next: null }),
  );
  expect(
    screen.getByText('1 scheduled, 1 already scheduled, 1 skipped in this batch.'),
  ).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Pause idle now' })).toBeEnabled();
  expect(client.admin.pauseIdleNow).toHaveBeenCalledTimes(1);
});

it('restores focus to Preview idle Sandboxes and announces loading and completion in a persistent polite live region (#4930)', async () => {
  const client = operatorClient();
  let finishPreview!: (result: AutoPausePreview) => void;
  let finishNext!: (result: AutoPausePreview) => void;
  client.admin.previewAutoPause
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finishPreview = resolve;
        }),
    )
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finishNext = resolve;
        }),
    );

  render(<AutoPauseControls client={client} disabled={false} />);
  const liveRegion = screen.getByRole('status');
  expect(liveRegion).toHaveAttribute('aria-live', 'polite');
  expect(liveRegion).toHaveAttribute('aria-atomic', 'true');
  expect(liveRegion).toHaveTextContent('');

  const previewButton = screen.getByRole('button', { name: 'Preview idle Sandboxes' });
  previewButton.focus();
  expect(previewButton).toHaveFocus();

  fireEvent.click(previewButton);
  expect(previewButton).toBeDisabled();
  expect(screen.getByRole('status')).toBe(liveRegion);
  expect(liveRegion).toHaveTextContent('Checking this batch…');

  await act(async () =>
    finishPreview({
      candidates: 0,
      next: 'sbx_cursor',
      refusals: [
        { sandbox_id: 'sbx_legacy', reason: 'legacy_log_expected_rows' },
        { sandbox_id: 'sbx_inactive', reason: 'sandbox_not_active' },
      ],
    }),
  );

  expect(screen.getByRole('status')).toBe(liveRegion);
  expect(liveRegion).toHaveTextContent(
    'Preview updated: 0 eligible Sandboxes, 2 refusals in this preview batch.',
  );
  expect(previewButton).toBeEnabled();
  expect(previewButton).toHaveFocus();

  // When Preview next batch finishes with no next cursor (unmounting the next button),
  // focus falls back cleanly to Preview idle Sandboxes rather than document.body.
  const nextButton = screen.getByRole('button', { name: 'Preview next batch' });
  nextButton.focus();
  fireEvent.click(nextButton);
  expect(liveRegion).toHaveTextContent('Checking this batch…');

  await act(async () => finishNext({ candidates: 1, next: null, refusals: [] }));
  expect(liveRegion).toHaveTextContent(
    'Preview updated: 1 eligible Sandbox in this preview batch.',
  );
  expect(previewButton).toHaveFocus();
});
