import { useEffect, useState } from 'react';
import type { RouteModuleLoadError } from './lazyRoute';

/**
 * The page module, or undefined while its code loads. React holds a page that waits in Suspense
 * on its loading state for up to 300 ms after the code arrived. This one appears at once.
 */
export function useRouteModule<Module>(route: {
  readonly getModule: () => Module | undefined;
  readonly load: () => Promise<Module>;
}): Module | undefined {
  const [module, setModule] = useState(route.getModule);
  const [failure, setFailure] = useState<RouteModuleLoadError>();
  useEffect(() => {
    if (module) return;
    let current = true;
    void route.load().then(
      (loaded) => {
        if (current) setModule(() => loaded);
      },
      (error: RouteModuleLoadError) => {
        if (current) setFailure(error);
      },
    );
    return () => {
      current = false;
    };
  }, [module, route]);
  if (failure) throw failure;
  return module;
}
