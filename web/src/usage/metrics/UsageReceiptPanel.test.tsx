import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import { renderWithQueryClient as render } from '../../test/query';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { createClient, type UsageReceiptView } from '@cma/client';
import { deferred } from '../../data/testing/deferred.test-support';
import { UsageReceiptPanel } from './UsageReceiptPanel';
import type { MetricsClient } from '../../data/usage/model';
import { metricsClient } from './testFixtures';

import { correctedView, originalEvidence, sandbox, periodStart } from './receipt.test-support';

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function captureExport() {
  const exportBlob = vi.fn<(blob: Blob) => string>().mockReturnValue('blob:fixture');
  vi.stubGlobal(
    'URL',
    class extends URL {
      static createObjectURL = exportBlob;
      static revokeObjectURL = vi.fn();
    },
  );
  vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => undefined);
  return exportBlob;
}

const previousView = {
  ...correctedView,
  receipt: { ...correctedView.receipt, ...originalEvidence, revision: 1, correction_of: null },
};

it('shows and exports the same corrected period, including observed zero and pending nulls', async () => {
  const user = userEvent.setup();
  const send = vi.fn(async (url: URL) => {
    const revision = url.searchParams.get('revision');
    return Response.json(revision === '1' ? previousView : correctedView);
  });
  const client = createClient({
    baseUrl: 'https://fixture.example.test',
    fetch: (request) => send(new URL(request instanceof Request ? request.url : request)),
  });
  const api = {
    ...metricsClient(),
    receipt: client.usageMetrics.receipt.bind(client.usageMetrics),
  };
  const exportBlob = captureExport();
  render(<UsageReceiptPanel api={api} sandbox={sandbox} atMs={periodStart} active />);
  expect(send).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Usage receipt' }));
  expect(await screen.findByText('Revision 2 · Corrected')).toBeVisible();
  await user.click(screen.getByText('CPU time (core-seconds)'));
  expect(screen.getByText(/Measured 0 · Allocation cap 9007199254740993/)).toBeVisible();
  expect(screen.getByText(/Estimated 1\/3/)).toBeVisible();
  expect(screen.getByText(/Pending · Quantity unavailable/)).toBeVisible();
  expect(screen.getByText('Known subtotal 1/3 · Complete quantity unavailable')).toBeVisible();
  expect(screen.getByText('Neighboring measurements, capped at allocation')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Download usage receipt JSON' }));
  const blob = exportBlob.mock.calls[0]?.[0];
  if (!blob) throw new Error('Expected a receipt download');
  const exported = await new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(reader.error);
    reader.readAsText(blob);
  });
  expect(JSON.parse(exported)).toEqual(correctedView);
  expect(send).toHaveBeenCalledTimes(2);
  expect(send.mock.calls[1]?.[0].searchParams.get('revision')).toBe('2');
  await user.click(screen.getByRole('button', { name: 'View previous revision' }));
  expect(await screen.findByText('Revision 1', { exact: true })).toBeVisible();
  expect(send.mock.calls[2]?.[0].searchParams.get('revision')).toBe('1');
});

async function startPendingExport() {
  const user = userEvent.setup();
  const pending = deferred<UsageReceiptView>();
  const receipt = vi
    .fn<NonNullable<MetricsClient['receipt']>>()
    .mockResolvedValueOnce(correctedView)
    .mockReturnValueOnce(pending.promise)
    .mockResolvedValue(previousView);
  const api = { ...metricsClient(), receipt };
  const exportBlob = captureExport();
  render(<UsageReceiptPanel api={api} sandbox={sandbox} atMs={periodStart} active />);
  await user.click(screen.getByRole('button', { name: 'Usage receipt' }));
  const button = await screen.findByRole('button', { name: 'Download usage receipt JSON' });
  await user.click(button);
  await waitFor(() => expect(button).toHaveAttribute('aria-disabled', 'true'));
  expect(receipt).toHaveBeenLastCalledWith(
    sandbox,
    expect.objectContaining({
      atMs: periodStart,
      revision: 2,
      expectedEvidence: correctedView.receipt,
    }),
  );
  return { user, pending, receipt, exportBlob, button, signal: receipt.mock.calls[1]?.[1].signal };
}

it('finishes the exact receipt download after an unsubmitted time edit', async () => {
  const { pending, receipt, exportBlob, button, signal } = await startPendingExport();
  const time = screen.getByLabelText('Time within period (local time)');
  fireEvent.change(time, { target: { value: '2026-02-01T00:00:00' } });

  expect(button).toHaveAttribute('aria-disabled', 'true');
  expect(signal?.aborted).toBe(false);
  expect(receipt).toHaveBeenCalledTimes(2);
  await act(async () => pending.resolve(correctedView));
  await waitFor(() => expect(exportBlob).toHaveBeenCalledOnce());
  expect(receipt).toHaveBeenCalledTimes(2);
});

it('cancels the pending download when navigating to a different receipt revision', async () => {
  const { user, pending, receipt, exportBlob, signal } = await startPendingExport();
  await user.click(screen.getByRole('button', { name: 'View previous revision' }));
  await screen.findByText('Revision 1', { exact: true });
  expect(receipt).toHaveBeenLastCalledWith(sandbox, expect.objectContaining({ revision: 1 }));
  expect(signal?.aborted).toBe(true);

  await act(async () => pending.resolve(correctedView));
  expect(exportBlob).not.toHaveBeenCalled();
});

it.each([
  { view: { schema_version: 1, receipt: null }, text: /Lifecycle history shows allocated usage/ },
  { view: undefined, text: /Usage receipts are unavailable/ },
])(
  'keeps unavailable and legacy periods distinct from pending evidence',
  async ({ view, text }) => {
    const user = userEvent.setup();
    const api = { ...metricsClient(), receipt: vi.fn().mockResolvedValue(view) };
    render(<UsageReceiptPanel api={api} sandbox={sandbox} atMs={periodStart} active />);
    await user.click(screen.getByRole('button', { name: 'Usage receipt' }));
    expect(await screen.findByText(text)).toBeVisible();
    expect(screen.queryByText('Pending')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Download/ })).not.toBeInTheDocument();
  },
);

it('withholds an export when the retained revision is no longer authorized', async () => {
  const user = userEvent.setup();
  const receipt = vi
    .fn()
    .mockResolvedValueOnce(correctedView)
    .mockRejectedValueOnce(new Error('Denied'));
  const api = { ...metricsClient(), receipt };
  const download = vi
    .spyOn(HTMLAnchorElement.prototype, 'click')
    .mockImplementation(() => undefined);
  render(<UsageReceiptPanel api={api} sandbox={sandbox} atMs={periodStart} active />);
  await user.click(screen.getByRole('button', { name: 'Usage receipt' }));
  await user.click(await screen.findByRole('button', { name: 'Download usage receipt JSON' }));
  expect(await screen.findByRole('alert')).toHaveTextContent(
    'This receipt could not be downloaded.',
  );
  expect(receipt).toHaveBeenLastCalledWith(sandbox, expect.objectContaining({ revision: 2 }));
  expect(download).not.toHaveBeenCalled();
});

it('keeps the selected second when looking up a sub-minute period', async () => {
  const user = userEvent.setup();
  const atMs = periodStart + 21_000;
  const receipt = vi.fn().mockResolvedValue({ schema_version: 1, receipt: null });
  const api = { ...metricsClient(), receipt };
  render(<UsageReceiptPanel api={api} sandbox={sandbox} atMs={atMs} active />);
  await user.click(screen.getByRole('button', { name: 'Usage receipt' }));
  await screen.findByText(/No measured receipt for this period/);
  expect(screen.getByLabelText('Time within period (local time)')).toHaveAttribute('step', '1');
  await user.click(screen.getByRole('button', { name: 'Find usage receipt' }));
  expect(receipt).toHaveBeenCalledTimes(2);
  expect(receipt).toHaveBeenLastCalledWith(sandbox, expect.objectContaining({ atMs }));
});
