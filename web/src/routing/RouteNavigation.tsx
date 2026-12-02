import { createContext, useCallback, useMemo, useState, type ReactNode } from 'react';
import { routePath, type AppRoute } from './routes';

interface Navigation {
  readonly path: string;
  readonly sequence: number;
  readonly restoreFocus: boolean;
  readonly retainFocusOn: (route: AppRoute) => void;
  readonly announce: (sequence: number, title: string) => void;
}

export const RouteNavigationContext = createContext<Navigation | undefined>(undefined);

export function RouteNavigation({
  route,
  backgroundRoute,
  children,
}: {
  readonly route: AppRoute;
  readonly backgroundRoute?: AppRoute;
  readonly children: ReactNode;
}) {
  const path = routePath(route);
  const returnPath =
    route.kind === 'usage' ? routePath(backgroundRoute ?? { kind: 'agent_manager' }) : undefined;
  const [arrival, setArrival] = useState({ path, returnPath, sequence: 0, restoreFocus: false });
  const [focusDestination, setFocusDestination] = useState<string>();
  const retainFocusOn = useCallback((destination: AppRoute) => {
    setFocusDestination(routePath(destination));
  }, []);
  if (path !== arrival.path) {
    if (focusDestination !== undefined) setFocusDestination(undefined);
    setArrival({
      path,
      returnPath,
      sequence: arrival.sequence + 1,
      restoreFocus:
        path === arrival.returnPath ||
        path === focusDestination ||
        // Authenticated home canonicalization should leave the skip link first in the tab order.
        (arrival.path === routePath({ kind: 'home' }) && route.kind === 'agent_manager'),
    });
  }
  const [announcement, setAnnouncement] = useState<{ sequence: number; title: string }>();
  const announce = useCallback((sequence: number, title: string) => {
    setAnnouncement((previous) =>
      previous?.sequence === sequence ? previous : { sequence, title },
    );
  }, []);
  const navigation = useMemo(
    () => ({ ...arrival, announce, retainFocusOn }),
    [arrival, announce, retainFocusOn],
  );
  return (
    <RouteNavigationContext value={navigation}>
      <div className="sr-only" aria-live="polite" data-route-announcement="" aria-atomic="true">
        {announcement?.sequence === arrival.sequence ? announcement.title : ''}
      </div>
      {children}
    </RouteNavigationContext>
  );
}
