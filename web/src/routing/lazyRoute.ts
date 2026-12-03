import { lazy } from 'react';

export class RouteModuleLoadError extends Error {
  constructor(cause: unknown) {
    super('A route module failed to load.', { cause });
  }
}

type RouteComponent = Awaited<ReturnType<Parameters<typeof lazy>[0]>>['default'];

export function lazyRoute<T extends RouteComponent>(load: () => Promise<{ default: T }>) {
  let loaded: { default: T } | undefined;
  let initialized = false;
  let pending: Promise<{ default: T }> | undefined;
  const loadModule = async () => {
    try {
      const module = await load();
      loaded = module;
      return module;
    } catch (error) {
      throw new RouteModuleLoadError(error);
    }
  };
  const prepare = () => (pending ??= loadModule());
  const component = lazy(() => {
    initialized = true;
    return prepare();
  });
  return Object.assign(component, {
    isLoaded: () => initialized && loaded !== undefined,
    getModule: () => loaded,
    load: prepare,
    preload: () => {
      // Keep a failed preparation for the route boundary to expose on arrival.
      void prepare().catch(() => {
        console.warn('A route module could not be prepared.');
      });
    },
  });
}
