import {
  createContext,
  useCallback,
  useMemo,
  useState,
  useSyncExternalStore,
  type ReactNode,
} from 'react';
import { useCmaClient } from '../api/context';
import { routeResourcePoint } from '../data/resourceProjection';
import { useResourceRefusals } from '../data/resourceQuery';
import { routePath, type AppRoute } from './routes';

interface RoutePublication {
  readonly scope: ReturnType<typeof useResourceRefusals>;
  readonly allowed: () => boolean;
}

interface Navigation {
  readonly path: string;
  readonly sequence: number;
  readonly restoreFocus: boolean;
  readonly retainFocusOn: (route: AppRoute) => void;
  readonly withdrawn: boolean;
  readonly capturePublication: () => RoutePublication | undefined;
  readonly announce: (sequence: number, title: string, publication?: RoutePublication) => void;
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
  const scope = useResourceRefusals(useCmaClient().resourceViews);
  const [kind, id] = routeResourcePoint(route) ?? [];
  const evidence = useSyncExternalStore(scope.subscribe, () =>
    kind && id !== undefined ? scope.current([kind, id]) : undefined,
  );
  const withdrawn = evidence?.withdrawn ?? false;
  const capturePublication = useCallback(() => {
    if (!kind || id === undefined) return;
    const generation = scope.snapshot();
    return { scope, allowed: () => !scope.blocks([kind, id], generation) };
  }, [id, kind, scope]);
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
  const [announcement, setAnnouncement] = useState<{
    sequence: number;
    title: string;
    publication?: RoutePublication;
  }>();
  const announce = useCallback(
    (sequence: number, title: string, publication?: RoutePublication) => {
      if (publication && !publication.allowed()) return;
      setAnnouncement((previous) =>
        previous && previous.sequence >= sequence ? previous : { sequence, title, publication },
      );
    },
    [],
  );
  const navigation = useMemo(
    () => ({ ...arrival, announce, capturePublication, retainFocusOn, withdrawn }),
    [arrival, announce, capturePublication, retainFocusOn, withdrawn],
  );
  const publication = announcement?.publication;
  const showAnnouncement =
    announcement?.sequence === arrival.sequence &&
    (!publication || (publication.scope === scope && publication.allowed()));
  return (
    <RouteNavigationContext value={navigation}>
      <div className="sr-only" aria-live="polite" data-route-announcement="" aria-atomic="true">
        {showAnnouncement ? announcement.title : ''}
      </div>
      {children}
    </RouteNavigationContext>
  );
}
