import { act, fireEvent, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { requestNavigation } from '../../routing/navigationGuard';
import { useUnsavedFormNavigation } from './useUnsavedFormNavigation';
import { renderInRouter as render } from '../../test/router';

function Editor({ dirty, name }: { readonly dirty: boolean; readonly name: string }) {
  const navigation = useUnsavedFormNavigation(dirty, {
    title: `Leave ${name}?`,
    description: `Your ${name} draft has unsaved changes.`,
    leaveLabel: 'Discard changes',
  });
  return (
    <>
      <button type="button" onClick={navigation.release}>
        Save {name}
      </button>
      {navigation.navigationPrompt}
    </>
  );
}

function blocksReload() {
  return !fireEvent(window, new Event('beforeunload', { cancelable: true }));
}

it('keeps protection with the other owner after a save', async () => {
  const user = userEvent.setup();
  const leave = vi.fn();
  const target = { url: '/another-page', state: null };
  const view = render(
    <>
      <Editor dirty name="first" />
      <Editor dirty name="second" />
    </>,
  );

  await user.click(screen.getByRole('button', { name: 'Save second' }));
  act(() => requestNavigation(target, leave));
  const confirm = await screen.findByRole('dialog', { name: 'Leave first?' });
  expect(within(confirm).getByText('Your first draft has unsaved changes.')).toBeVisible();
  expect(leave).not.toHaveBeenCalled();
  await user.click(within(confirm).getByRole('button', { name: 'Stay' }));
  expect(leave).not.toHaveBeenCalled();
  expect(blocksReload()).toBe(true);

  view.rerender(<Editor dirty name="first" />);
  act(() => requestNavigation(target, leave));
  await user.click(await screen.findByRole('button', { name: 'Discard changes' }));
  expect(leave).toHaveBeenCalledOnce();

  view.rerender(<Editor dirty={false} name="first" />);
  expect(blocksReload()).toBe(false);
});

it('protects path and query changes while allowing movement within the page', async () => {
  const user = userEvent.setup();
  const leave = vi.fn();
  render(<Editor dirty name="profile" />);
  const path = window.location.pathname + window.location.search;
  act(() => requestNavigation({ url: `${path}#details`, state: null }, leave));
  expect(leave).toHaveBeenCalledOnce();

  act(() =>
    requestNavigation({ url: `${window.location.pathname}?view=history`, state: null }, leave),
  );
  const confirm = await screen.findByRole('dialog', { name: 'Leave profile?' });
  expect(leave).toHaveBeenCalledOnce();
  await user.click(within(confirm).getByRole('button', { name: 'Stay' }));

  await user.click(screen.getByRole('button', { name: 'Save profile' }));
  expect(blocksReload()).toBe(false);
  act(() => requestNavigation({ url: '/another-page', state: null }, leave));
  expect(leave).toHaveBeenCalledTimes(2);
});
