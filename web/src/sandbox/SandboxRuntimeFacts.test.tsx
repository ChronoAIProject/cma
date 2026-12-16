import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import type { SandboxRuntimeUpdate } from '../api/types';
import { SandboxRuntimeFacts } from './SandboxRuntimeFacts';

afterEach(() => vi.unstubAllGlobals());
const update = {
  currentVersion: 'runtime@sha256:fixture',
  latestVersion: 'runtime:new',
  updateAvailable: true,
  state: 'available',
  canUpdate: true,
  preservesHome: true,
} satisfies SandboxRuntimeUpdate;

function clipboard(writeText = vi.fn().mockResolvedValue(undefined)) {
  vi.stubGlobal('navigator', { clipboard: { writeText } });
  return writeText;
}
const copy = async () =>
  act(async () => fireEvent.click(screen.getByRole('button', { name: 'Copy technical details' })));

it('copies the displayed runtime facts only after an explicit action', async () => {
  const write = clipboard();
  render(<SandboxRuntimeFacts update={update} />);
  expect(write).not.toHaveBeenCalled();
  await copy();
  expect(write).toHaveBeenCalledExactlyOnceWith(
    'Current runtime: runtime@sha256:fixture\nLatest runtime: runtime:new',
  );
  expect(screen.getByRole('status')).toHaveTextContent('Technical details copied.');
});

it.each(['denied', 'unavailable'])(
  'provides selected, read-only text when clipboard is %s',
  async (mode) => {
    if (mode === 'denied') clipboard(vi.fn().mockRejectedValue(new Error('Clipboard denied')));
    else vi.stubGlobal('navigator', {});
    render(<SandboxRuntimeFacts update={update} />);
    await copy();
    const field = screen.getByRole<HTMLTextAreaElement>('textbox', {
      name: 'Technical details to copy',
    });
    expect(screen.getByRole('status')).toHaveTextContent('Copy unavailable.');
    expect(field).toHaveFocus();
    expect(field).toHaveAttribute('readonly');
    expect(field.selectionStart).toBe(0);
    expect(field.selectionEnd).toBe(field.value.length);
    expect(field.value).toContain(update.currentVersion);
  },
);

it('does not report an older copy result for changed facts', async () => {
  let resolve!: () => void;
  clipboard(
    vi.fn().mockReturnValue(
      new Promise<void>((done) => {
        resolve = done;
      }),
    ),
  );
  const view = render(<SandboxRuntimeFacts update={update} />);
  await copy();
  view.rerender(<SandboxRuntimeFacts update={{ ...update, currentVersion: 'runtime:changed' }} />);
  await act(async () => resolve());
  expect(screen.queryByRole('status')).not.toBeInTheDocument();
  expect(screen.getByText('runtime:changed')).toBeVisible();
});

it('keeps the latest copy failure when an older attempt completes later', async () => {
  let resolve!: () => void;
  clipboard(
    vi
      .fn()
      .mockReturnValueOnce(
        new Promise<void>((done) => {
          resolve = done;
        }),
      )
      .mockRejectedValueOnce(new Error('Clipboard denied')),
  );
  render(<SandboxRuntimeFacts update={update} />);
  await copy();
  await copy();
  await act(async () => resolve());
  expect(screen.getByRole('status')).toHaveTextContent('Copy unavailable.');
  expect(screen.getByRole('textbox')).toHaveFocus();
});
