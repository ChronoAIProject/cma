import { lazy } from 'react';

export class RouteModuleLoadError extends Error {
  constructor(cause: unknown) {
    super('A route module failed to load.', { cause });
  }
}

export const lazyRoute: typeof lazy = (load) =>
  lazy(async () => {
    try {
      return await load();
    } catch (error) {
      throw new RouteModuleLoadError(error);
    }
  });
