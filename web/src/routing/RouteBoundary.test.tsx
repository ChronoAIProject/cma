import { act, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { RouteBoundary, type RouteView } from './RouteBoundary';
import { useAppRouter } from './routes';

afterEach(() => window.history.replaceState(null, '', '/'));

const landmark = { id: 'current-main' };
const ready = (heading: string): RouteView => ({
  kind: 'ready',
  content: (
    <>
      <h1>{heading}</h1>
      <button>Keep focus here</button>
    </>
  ),
});

it('focuses the committed destination through navigation and popstate and preserves focus on refresh', () => {
  window.history.replaceState(null, '', '/agents');
  function Frame({ name }: { name: string }) {
    const { route, navigate } = useAppRouter();
    return (
      <>
        <button onClick={() => navigate({ kind: 'not_found', pathname: '/missing' })}>
          Navigate
        </button>
        <RouteBoundary
          route={route}
          landmark={landmark}
          view={ready(route.kind === 'inventory' ? name : 'Page not found')}
        />
      </>
    );
  }
  const { rerender } = render(<Frame name="Agents" />);
  const navigate = screen.getByRole('button', { name: 'Navigate' });
  navigate.focus();
  act(() => navigate.click());
  expect(window.location.pathname).toBe('/missing');
  expect(document.title).toBe('Page not found · CMA');
  expect(screen.getByRole('heading', { name: 'Page not found' })).toHaveFocus();
  act(() => {
    window.history.replaceState(null, '', '/agents');
    window.dispatchEvent(new PopStateEvent('popstate'));
  });
  expect(screen.getByRole('heading', { name: 'Agents' })).toHaveFocus();
  const action = screen.getByRole('button', { name: 'Keep focus here' });
  action.focus();
  rerender(<Frame name="Refreshed Agents" />);
  expect(action).toHaveFocus();
});

it('waits for a deep-link anchor in the current main and ignores an outside match', async () => {
  window.history.replaceState(null, '', '/docs#late');
  const show = (view: RouteView) => (
    <>
      <h2 id="late">Other surface</h2>
      <RouteBoundary route={{ kind: 'docs' }} landmark={landmark} view={view} />
    </>
  );
  const { rerender } = render(show({ kind: 'loading', message: 'Loading section' }));
  expect(screen.getByRole('status')).toHaveTextContent('Loading section');
  expect(screen.getByRole('heading', { name: 'Other surface' })).not.toHaveFocus();
  await act(async () =>
    rerender(show({ kind: 'ready', content: <h2 id="late">Current section</h2> })),
  );
  expect(screen.getByRole('heading', { name: 'Current section' })).toHaveFocus();
});

it('exposes an error recovery action and keeps hidden titles from replacing the active title', () => {
  const retry = vi.fn();
  render(
    <>
      <RouteBoundary
        route={{ kind: 'docs' }}
        documentTitle="Hidden"
        foreground={false}
        landmark={{ id: 'hidden-main', hidden: true }}
        view={ready('Hidden')}
      />
      <RouteBoundary
        route={{ kind: 'not_found', pathname: '/missing' }}
        landmark={landmark}
        view={{ kind: 'error', message: 'Could not open page', retry }}
      />
    </>,
  );
  expect(screen.getAllByRole('main')).toHaveLength(1);
  expect(screen.getByRole('heading', { name: 'Could not open page' })).toHaveFocus();
  expect(document.title).toBe('Page not found · CMA');
  act(() => screen.getByRole('button', { name: 'Try again' }).click());
  expect(retry).toHaveBeenCalledOnce();
});
