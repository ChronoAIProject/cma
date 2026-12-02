import { lazy, useState, type ReactNode } from 'react';
import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { QueryClient, QueryClientProvider, useSuspenseQuery } from '@tanstack/react-query';
import { expect, it, vi } from 'vitest';
import { RouteBoundary } from './RouteBoundary';
import { RouteNavigation } from './RouteNavigation';
import type { AppRoute } from './routes';

function NavigationFixture({ children }: { readonly children: ReactNode }) {
  const [route, setRoute] = useState<AppRoute>({ kind: 'agent_manager' });
  return (
    <RouteNavigation route={route}>
      <button onClick={() => setRoute({ kind: 'docs' })}>Open documentation</button>
      <button>Outside the page</button>
      <main>
        <RouteBoundary route={route}>
          {route.kind === 'docs' ? children : <h1>Agent Manager</h1>}
        </RouteBoundary>
      </main>
    </RouteNavigation>
  );
}

function lazyHeading() {
  let resolve: (component: { default: () => ReactNode }) => void = () => {};
  const promise = new Promise<{ default: () => ReactNode }>((done) => {
    resolve = done;
  });
  const Heading = lazy(() => promise);
  return { Heading, show: () => resolve({ default: () => <h1>Documentation</h1> }) };
}

it('waits for the lazy destination and focuses and announces its heading once', async () => {
  const user = userEvent.setup();
  const { Heading, show } = lazyHeading();
  const draw = () => (
    <NavigationFixture>
      <Heading />
    </NavigationFixture>
  );
  const { container, rerender } = render(draw());
  const announcement = container.querySelector('[data-route-announcement]');
  expect(announcement).toBeEmptyDOMElement();
  await user.click(screen.getByRole('button', { name: 'Open documentation' }));
  expect(screen.getByRole('status')).toHaveTextContent('Loading documentation');
  expect(announcement).toBeEmptyDOMElement();

  await act(async () => show());
  const heading = await screen.findByRole('heading', { name: 'Documentation' });
  expect(heading).toHaveFocus();
  expect(document.title).toBe('Documentation · CMA');
  expect(announcement).toHaveTextContent('Documentation');

  await user.click(screen.getByRole('button', { name: 'Outside the page' }));
  rerender(draw());
  expect(screen.getByRole('button', { name: 'Outside the page' })).toHaveFocus();
  expect(announcement).toHaveTextContent('Documentation');
});

it('preserves a user focus move while the next route is suspended', async () => {
  const user = userEvent.setup();
  const { Heading, show } = lazyHeading();
  render(
    <NavigationFixture>
      <Heading />
    </NavigationFixture>,
  );
  await user.click(screen.getByRole('button', { name: 'Open documentation' }));
  const outside = screen.getByRole('button', { name: 'Outside the page' });
  await user.click(outside);
  await act(async () => show());
  await screen.findByRole('heading', { name: 'Documentation' });
  expect(outside).toHaveFocus();
});

it('resets the failed query before a route retry', async () => {
  const user = userEvent.setup();
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const queryFn = vi
    .fn<() => Promise<string>>()
    .mockRejectedValueOnce(new Error('Fixture network failure'))
    .mockResolvedValueOnce('Loaded documentation');
  function Documentation() {
    const { data } = useSuspenseQuery({ queryKey: ['documentation'], queryFn });
    return <h1>{data}</h1>;
  }
  const { unmount } = render(
    <QueryClientProvider client={client}>
      <NavigationFixture>
        <Documentation />
      </NavigationFixture>
    </QueryClientProvider>,
  );
  await user.click(screen.getByRole('button', { name: 'Open documentation' }));
  const retry = await screen.findByRole('button', { name: 'Retry' });
  expect(screen.getByRole('heading', { name: 'This page couldn’t open' })).toBeVisible();
  expect(screen.queryByText('Fixture network failure')).toBeNull();
  await user.click(retry);
  await waitFor(() =>
    expect(screen.getByRole('heading', { name: 'Loaded documentation' })).toBeVisible(),
  );
  expect(queryFn).toHaveBeenCalledTimes(2);
  expect(screen.getByRole('heading', { name: 'Loaded documentation' })).toHaveFocus();
  expect(document.title).toBe('Loaded documentation · CMA');
  unmount();
  client.clear();
});
