import { openSettingsEditors } from '../test/settingsTestSupport';
import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import { ApiError } from '@cma/client';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import { PlatformSettings } from './PlatformSettings';
import { operatorClient, settings, stored } from './testFixtures';

it.each([408, 503])('retains drafts until review after HTTP %i', async (status) => {
  const client = operatorClient();
  const latest = { ...stored, revision: 9, settings: { ...settings, future: 'newer' } };
  client.admin.readSettings
    .mockResolvedValueOnce(stored)
    .mockRejectedValueOnce(new ApiError(status, 'Settings unavailable'))
    .mockResolvedValue(latest);
  render(<PlatformSettings client={client} />);
  await openSettingsEditors();
  const label = 'Agent log retention (days)';
  fireEvent.change(screen.getByLabelText(label, { selector: 'input' }), {
    target: { value: '45' },
  });

  await act(async () => {
    window.dispatchEvent(new Event('offline'));
    window.dispatchEvent(new Event('online'));
  });
  expect(await screen.findByRole('alert')).toHaveTextContent('Settings unavailable');
  expect(screen.getByLabelText(label, { selector: 'input' })).toHaveValue(45);
  expect(screen.getByRole('button', { name: 'Save settings' })).toBeDisabled();
  await userEvent.click(screen.getByRole('button', { name: 'Retry settings' }));

  const review = screen.getByRole('button', { name: 'Review retained draft' });
  await waitFor(() => expect(review).toBeEnabled());
  expect(screen.getByLabelText(label, { selector: 'input' })).toHaveValue(45);
  expect(screen.getByRole('button', { name: 'Save settings' })).toBeDisabled();
  await userEvent.click(review);
  await userEvent.click(screen.getByRole('button', { name: 'Save settings' }));
  await waitFor(() =>
    expect(client.admin.replaceSettings).toHaveBeenCalledExactlyOnceWith(
      {
        expected_revision: 9,
        settings: { ...latest.settings, retention: { agent_log_days: 45 } },
      },
      { signal: expect.any(AbortSignal) },
    ),
  );
});

it.each([401, 403])('keeps drafts withdrawn after HTTP %i', async (status) => {
  const client = operatorClient();
  client.admin.readSettings
    .mockResolvedValueOnce(stored)
    .mockRejectedValueOnce(new ApiError(status, 'Settings access denied'))
    .mockRejectedValueOnce(new ApiError(503, 'Settings unavailable'))
    .mockResolvedValue(stored);
  render(<PlatformSettings client={client} />);
  await openSettingsEditors();
  const label = 'Agent log retention (days)';
  fireEvent.change(screen.getByLabelText(label, { selector: 'input' }), {
    target: { value: '45' },
  });

  await act(async () => {
    window.dispatchEvent(new Event('offline'));
    window.dispatchEvent(new Event('online'));
  });
  const notice = await screen.findByRole('alert');
  expect(notice).toHaveTextContent(
    status === 401
      ? 'Sign in again to continue.'
      : 'This account does not have permission for this operation.',
  );
  expect(notice).not.toHaveTextContent('Settings access denied');
  expect(screen.queryByRole('button', { name: 'Save settings' })).not.toBeInTheDocument();
  await userEvent.click(screen.getByRole('button', { name: 'Retry settings' }));
  expect(await screen.findByRole('alert')).toHaveTextContent('Settings unavailable');
  expect(screen.queryByRole('button', { name: 'Save settings' })).not.toBeInTheDocument();

  await userEvent.click(screen.getByRole('button', { name: 'Retry settings' }));
  await openSettingsEditors();
  expect(screen.getByLabelText(label, { selector: 'input' })).toHaveValue(
    stored.settings.retention.agent_log_days,
  );
  expect(screen.queryByRole('button', { name: 'Review retained draft' })).not.toBeInTheDocument();
  expect(client.admin.replaceSettings).not.toHaveBeenCalled();
});

it('refreshes clean settings after edited numeric values are restored', async () => {
  const client = operatorClient();
  render(<PlatformSettings client={client} />);
  await openSettingsEditors();
  for (const label of [
    'Agent log retention (days)',
    'Sandboxes per user',
    'Visitor Sandboxes',
    'Visitor launches per day',
  ]) {
    const input = (await screen.findByLabelText(label, { selector: 'input' })) as HTMLInputElement;
    const original = input.value;
    fireEvent.change(input, { target: { value: '-1' } });
    fireEvent.change(input, { target: { value: original } });
  }
  await userEvent.click(screen.getByRole('button', { name: 'Refresh settings availability' }));
  await waitFor(() => expect(client.admin.readSettings).toHaveBeenCalledTimes(2));
  expect(screen.queryByText(/Your draft is retained/)).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Save settings' })).toBeEnabled();
  expect(client.admin.replaceSettings).not.toHaveBeenCalled();
});

it('loads a newer revision on a clean refresh and preserves compatibility fields', async () => {
  const client = operatorClient();
  const latest = {
    ...stored,
    revision: 9,
    settings: { ...settings, future: 'newer', retention: { agent_log_days: 45 } },
  };
  client.admin.readSettings.mockResolvedValueOnce(stored).mockResolvedValue(latest);
  render(<PlatformSettings client={client} />);
  await openSettingsEditors();
  await userEvent.click(
    await screen.findByRole('button', { name: 'Refresh settings availability' }),
  );
  await screen.findByText('Revision 9');
  expect(screen.getByLabelText('Agent log retention (days)')).toHaveValue(45);
  await userEvent.click(screen.getByRole('button', { name: 'Save settings' }));
  await waitFor(() =>
    expect(client.admin.replaceSettings).toHaveBeenCalledWith(
      {
        expected_revision: 9,
        settings: latest.settings,
      },
      { signal: expect.any(AbortSignal) },
    ),
  );
});

it('retains actual edits across a refresh and allows explicit review', async () => {
  const client = operatorClient();
  render(<PlatformSettings client={client} />);
  await openSettingsEditors();
  const input = await screen.findByLabelText('Sandboxes per user', { selector: 'input' });
  fireEvent.change(input, { target: { value: '11' } });
  await userEvent.click(screen.getByRole('button', { name: 'Refresh settings availability' }));
  await screen.findByText(/Your draft is retained/);
  expect(input).toHaveValue(11);
  expect(screen.getByRole('button', { name: 'Save settings' })).toBeDisabled();
  expect(client.admin.replaceSettings).not.toHaveBeenCalled();
});

it('keeps the draft after refresh failure without sending a write', async () => {
  const client = operatorClient();
  client.admin.readSettings
    .mockResolvedValueOnce(stored)
    .mockRejectedValue(new Error('Unavailable'));
  render(<PlatformSettings client={client} />);
  await openSettingsEditors();
  const input = await screen.findByLabelText('Sandboxes per user', { selector: 'input' });
  fireEvent.change(input, { target: { value: '11' } });
  await userEvent.click(screen.getByRole('button', { name: 'Refresh settings availability' }));
  await screen.findByRole('alert');
  expect(input).toHaveValue(11);
  expect(client.admin.replaceSettings).not.toHaveBeenCalled();
});

it('prevents edits and overlapping writes while a clean refresh is pending', async () => {
  const client = operatorClient();
  let finish!: (value: typeof stored) => void;
  client.admin.readSettings.mockResolvedValueOnce(stored).mockImplementation(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  render(<PlatformSettings client={client} />);
  await openSettingsEditors();
  const refresh = await screen.findByRole('button', { name: 'Refresh settings availability' });
  await userEvent.dblClick(refresh);
  expect(client.admin.readSettings).toHaveBeenCalledTimes(2);
  expect(refresh).toBeDisabled();
  expect(screen.getByLabelText('Sandboxes per user', { selector: 'input' })).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Refreshing' })).toBeDisabled();
  await act(async () => finish({ ...stored, revision: 8 }));
  expect(screen.getByText('Revision 8')).toBeInTheDocument();
  expect(client.admin.replaceSettings).not.toHaveBeenCalled();
});

it('clears draft review after all edits are restored without clearing write recovery', async () => {
  const client = operatorClient();
  render(<PlatformSettings client={client} />);
  await openSettingsEditors();
  const input = await screen.findByLabelText('Sandboxes per user', { selector: 'input' });
  fireEvent.change(input, { target: { value: '11' } });
  await userEvent.click(screen.getByRole('button', { name: 'Refresh settings availability' }));
  await screen.findByText(/Your draft is retained/);
  fireEvent.change(input, { target: { value: '10' } });
  await userEvent.click(screen.getByRole('button', { name: 'Refresh settings availability' }));
  await waitFor(() => expect(screen.queryByText(/Your draft is retained/)).not.toBeInTheDocument());
  expect(client.admin.replaceSettings).not.toHaveBeenCalled();
});

it('keeps an uncertain write in review across repeated clean refreshes', async () => {
  const client = operatorClient();
  client.admin.replaceSettings.mockRejectedValue(new Error('Disconnected'));
  render(<PlatformSettings client={client} />);
  await openSettingsEditors();
  await userEvent.click(await screen.findByRole('button', { name: 'Save settings' }));
  await screen.findByText(/Your draft is retained/);
  for (let attempt = 0; attempt < 2; attempt += 1) {
    await userEvent.click(screen.getByRole('button', { name: 'Refresh settings availability' }));
    await waitFor(() =>
      expect(screen.getByRole('button', { name: 'Refresh settings availability' })).toBeEnabled(),
    );
    expect(screen.getByText(/Your draft is retained/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Save settings' })).toBeDisabled();
  }
  expect(client.admin.replaceSettings).toHaveBeenCalledOnce();
});
