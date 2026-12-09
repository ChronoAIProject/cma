import { act, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { RouteContentBoundary } from './RouteBoundary';
import { lazyRoute } from './lazyRoute';

describe('lazyRoute readiness', () => {
  it('reports readiness only after the route module resolves and renders its props', async () => {
    const Page = ({ title }: { readonly title: string }) => <h1>{title}</h1>;
    let resolve!: (module: { default: typeof Page }) => void;
    const load = vi.fn(
      () =>
        new Promise<{ default: typeof Page }>((done) => {
          resolve = done;
        }),
    );
    const Route = lazyRoute(load);
    expect(Route.isLoaded()).toBe(false);
    expect(load).not.toHaveBeenCalled();
    render(
      <RouteContentBoundary resetKey="example" fallback={<p>Loading route</p>}>
        <Route title="Destination" />
      </RouteContentBoundary>,
    );
    expect(screen.getByText('Loading route')).toBeVisible();
    expect(Route.isLoaded()).toBe(false);
    await act(async () => resolve({ default: Page }));
    expect(screen.getByRole('heading', { name: 'Destination' })).toBeVisible();
    expect(Route.isLoaded()).toBe(true);
    expect(load).toHaveBeenCalledOnce();
  });

  it('shares an intent preload with the first render without marking an uninitialized route ready', async () => {
    const load = vi.fn(async () => ({ default: () => <h1>Prepared destination</h1> }));
    const Route = lazyRoute(load);
    expect(Route.getModule()).toBeUndefined();
    await act(async () => {
      Route.preload();
      Route.preload();
    });
    expect(load).toHaveBeenCalledOnce();
    expect(Route.getModule()).toBe(await Route.load());
    expect(Route.isLoaded()).toBe(false);
    render(
      <RouteContentBoundary resetKey="example" fallback={<p>Loading route</p>}>
        <Route />
      </RouteContentBoundary>,
    );
    expect(await screen.findByRole('heading', { name: 'Prepared destination' })).toBeVisible();
    expect(Route.isLoaded()).toBe(true);
    expect(load).toHaveBeenCalledOnce();
  });

  it('keeps failed imports unready and exposes route module recovery', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    const warning = vi.spyOn(console, 'warn').mockImplementation(() => {});
    const Route = lazyRoute(() => {
      throw new TypeError('Synthetic module failure');
    });
    try {
      await act(async () => {
        Route.preload();
      });
      render(
        <RouteContentBoundary resetKey="example" fallback={<p>Loading route</p>}>
          <Route />
        </RouteContentBoundary>,
      );
      expect(await screen.findByRole('button', { name: 'Reload page' })).toBeEnabled();
      expect(Route.getModule()).toBeUndefined();
      expect(Route.isLoaded()).toBe(false);
      expect(warning).toHaveBeenCalledWith('A route module failed to load.');
    } finally {
      error.mockRestore();
      warning.mockRestore();
    }
  });
});
