import { lazyRoute } from '../routing/lazyRoute';

/** The page has its own chunk, which the navigation prepares before it opens. */
export const Operations = lazyRoute(() =>
  import('./Operations').then((module) => ({ default: module.Operations })),
);
