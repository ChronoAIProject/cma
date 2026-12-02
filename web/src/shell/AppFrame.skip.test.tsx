import { fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { AppFrame } from './AppFrame';

beforeEach(() => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      disconnect() {}
    },
  );
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
    width: 1600,
  } as DOMRect);
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function frame(path: string) {
  return (
    <AppFrame
      detailsOpen={false}
      sidebar={<a href="/agents">Agents</a>}
      center={
        <main id="agent-main" tabIndex={-1}>
          <button type="button">Current Agent action</button>
        </main>
      }
      mainContent={{ id: 'agent-main', path }}
    />
  );
}

it('updates the skip target on both Agent switches and resumes Tab inside main', async () => {
  const user = userEvent.setup();
  const routes = ['/agents/one', '/agents/two', '/agents/one'];
  const { rerender } = render(frame(routes[0]!));
  for (const path of routes) {
    rerender(frame(path));
    const skip = screen.getByRole('link', { name: 'Skip to main content' });
    expect(skip).toHaveAttribute('href', `${path}#agent-main`);
    skip.focus();
    await user.keyboard('{Enter}');
    expect(screen.getByRole('main')).toHaveFocus();
    await user.tab();
    expect(screen.getByRole('button', { name: 'Current Agent action' })).toHaveFocus();
  }
});

it('preserves native modified activation of the current Agent skip link', () => {
  render(frame('/agents/two'));
  const skip = screen.getByRole('link', { name: 'Skip to main content' });
  const click = new MouseEvent('click', { bubbles: true, cancelable: true, metaKey: true });
  let handled = false;
  // Observe cancellation after React's handler and keep jsdom from navigating.
  document.addEventListener(
    'click',
    (event) => {
      handled = event.defaultPrevented;
      event.preventDefault();
    },
    { once: true },
  );
  fireEvent(skip, click);
  expect(handled).toBe(false);
  expect(screen.getByRole('main')).not.toHaveFocus();
});
