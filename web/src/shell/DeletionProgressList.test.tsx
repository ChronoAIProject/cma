import { ToastRegion } from '../ui/ToastRegion';
import { fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { DeletionProgressList } from './DeletionProgressList';
import { delayedRetirementFixture } from '../test/hierarchy';

const sentinel = '02468ace13579bdf02468ace13579bdf';
const rawError = 'SYNTHETIC_RAW_ERROR: upstream deletion failed';
const sandboxes = [
  { id: sentinel, name: 'Readable environment name', status: 'active' as const },
  { id: 'sbx_other_identifier', name: 'Another environment', status: 'retiring' as const },
];
const clipboard = Object.getOwnPropertyDescriptor(navigator, 'clipboard');
afterEach(() => {
  if (clipboard) Object.defineProperty(navigator, 'clipboard', clipboard);
  else Reflect.deleteProperty(navigator, 'clipboard');
});

it('keeps accepted and retiring status truthful and each identifier action separate', async () => {
  const user = userEvent.setup();
  const write = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue();
  const onViewStatus = vi.fn();
  const view = render(
    <>
      <DeletionProgressList sandboxes={sandboxes} onViewStatus={onViewStatus} />
      <ToastRegion />
    </>,
  );
  await user.click(screen.getByText('Cleaning up 2 sandboxes'));
  const rows = screen.getAllByRole('listitem');
  expect(within(rows[0]!).getByText('Deletion requested')).toBeVisible();
  expect(within(rows[1]!).getByText('Deleting')).toBeVisible();
  expect(view.container.querySelector('button button')).toBeNull();
  expect(view.container.querySelector('.deletion-progress__full')).toBeNull();
  await user.click(
    within(rows[1]!).getByRole('button', {
      name: 'Copy support reference for Another environment',
    }),
  );
  expect(write).toHaveBeenCalledExactlyOnceWith(sandboxes[1]!.id);
  expect(screen.getByRole('status')).toHaveTextContent('Support reference copied.');
  expect(within(rows[0]!).queryByRole('status')).not.toBeInTheDocument();
  expect(onViewStatus).not.toHaveBeenCalled();
  await user.click(
    within(rows[0]!).getByRole('button', { name: 'View status for Readable environment name' }),
  );
  expect(onViewStatus).toHaveBeenCalledExactlyOnceWith(sandboxes[0]!.id);
  write.mockRestore();
});

it.each(['denied', 'missing'] as const)(
  'keeps the reference private when clipboard is %s',
  async (failure) => {
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value:
        failure === 'missing'
          ? undefined
          : {
              writeText: vi.fn().mockRejectedValue(new DOMException(rawError, 'NotAllowedError')),
            },
    });
    const onViewStatus = vi.fn();
    const view = render(
      <>
        <DeletionProgressList sandboxes={sandboxes} onViewStatus={onViewStatus} />
        <ToastRegion />
      </>,
    );
    fireEvent.click(screen.getByText('Cleaning up 2 sandboxes'));
    fireEvent.click(
      screen.getByRole('button', { name: 'Copy support reference for Readable environment name' }),
    );
    await screen.findByText('Copy unavailable. Try again or contact support.', {
      selector: 'li span',
    });
    expect(view.container.outerHTML).not.toContain(sentinel);
    expect(view.container.outerHTML).not.toContain(rawError);
    expect(onViewStatus).not.toHaveBeenCalled();
  },
);

it('uses the singular for one Sandbox being cleaned up', () => {
  render(<DeletionProgressList sandboxes={sandboxes.slice(0, 1)} onViewStatus={vi.fn()} />);
  expect(screen.getByText('Cleaning up 1 sandbox')).toBeVisible();
});

it('does not render an empty disclosure', () => {
  const { container } = render(<DeletionProgressList sandboxes={[]} onViewStatus={vi.fn()} />);
  expect(container).toBeEmptyDOMElement();
});

it('keeps UNKNOWN requests distinct in a mixed footer', async () => {
  const user = userEvent.setup();
  render(
    <DeletionProgressList
      sandboxes={[
        sandboxes[0]!,
        { id: 'sbx_unknown', name: 'Unconfirmed environment', unknown: true },
      ]}
      onViewStatus={vi.fn()}
    />,
  );
  await user.click(screen.getByText('2 deletions need checking'));
  expect(screen.getByText('Deletion not confirmed')).toBeVisible();
  expect(screen.getByText('Deletion requested')).toBeVisible();
  expect(screen.queryByText('Deleting')).not.toBeInTheDocument();
});

it('does not treat a delayed non-retirement operation as a deletion deadline', async () => {
  const delayed = delayedRetirementFixture();
  const user = userEvent.setup();
  render(
    <DeletionProgressList
      sandboxes={[
        delayed,
        { ...delayed, id: 'sbx_other', name: 'Another Sandbox', status: 'reviving' },
      ]}
      onViewStatus={vi.fn()}
    />,
  );
  await user.click(screen.getByText('2 deletions need checking'));
  const rows = screen.getAllByRole('listitem');
  expect(within(rows[0]!).getByText('Cleanup taking longer')).toBeVisible();
  expect(within(rows[1]!).getByText('Deletion requested')).toBeVisible();
  expect(within(rows[0]!).getByText(/expected deletion time has passed/)).toBeVisible();
  expect(within(rows[1]!).queryByText(/expected deletion time has passed/)).not.toBeInTheDocument();
});

it('falls back to human copy for generated names and passes the exact reference to recovery', async () => {
  const user = userEvent.setup();
  const onViewStatus = vi.fn();
  const { container } = render(
    <DeletionProgressList
      sandboxes={[{ ...sandboxes[0]!, name: `${rawError} ${sentinel}` }]}
      onViewStatus={onViewStatus}
    />,
  );
  await user.click(screen.getByText('Cleaning up 1 sandbox'));
  expect(screen.getByText('Environment')).toHaveAttribute('title', 'Environment');
  expect(container.outerHTML).not.toContain(sentinel);
  expect(container.outerHTML).not.toContain(rawError);
  await user.click(screen.getByRole('button', { name: 'View status for Environment' }));
  expect(onViewStatus).toHaveBeenCalledExactlyOnceWith(sentinel);
});
