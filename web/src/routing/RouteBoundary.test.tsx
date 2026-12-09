import { lazy, useState, type ReactNode } from 'react';
import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { useRouteQueryFixture } from '../data/testing/routeQuery.test-support';
import { renderWithQueryClient } from '../test/query';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import { RouteBoundary } from './RouteBoundary';
import { RouteNavigation } from './RouteNavigation';
import type { AppRoute } from './routes';

it('keeps Usage in the tab title until the retained Artifact becomes active again', () => {
  const artifact = { kind: 'document', documentId: 'brief' } as const;
  const usage = { kind: 'usage' } as const;
  function Artifact({ name }: { readonly name: string }) {
    useDocumentTitle(name, 'task');
    return <h1>{name}</h1>;
  }
  const draw = (route: AppRoute, name: string) => (
    <RouteNavigation route={route}>
      <RouteBoundary route={artifact} managesTitle="initial">
        <Artifact name={name} />
      </RouteBoundary>
      <RouteBoundary route={usage} focus={false}>
        <h1>Your usage</h1>
      </RouteBoundary>
    </RouteNavigation>
  );
  const { rerender } = render(draw(artifact, 'Project brief'));
  expect(document.title).toBe('Project brief · CMA');
  rerender(draw(usage, 'Project brief'));
  expect(document.title).toBe('Your usage · CMA');
  rerender(draw(usage, 'Revised brief'));
  expect(document.title).toBe('Your usage · CMA');
  rerender(draw(artifact, 'Revised brief'));
  expect(document.title).toBe('Revised brief · CMA');
});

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
  const queryFn = vi
    .fn<() => Promise<string>>()
    .mockRejectedValueOnce(new Error('Fixture network failure'))
    .mockResolvedValueOnce('Loaded documentation');
  function Documentation() {
    return <h1>{useRouteQueryFixture(queryFn)}</h1>;
  }
  renderWithQueryClient(
    <NavigationFixture>
      <Documentation />
    </NavigationFixture>,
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
});
