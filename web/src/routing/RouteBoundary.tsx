import {
  useEffect,
  useRef,
  type ComponentPropsWithRef,
  type MouseEvent,
  type ReactNode,
  type RefObject,
} from 'react';
import { routePath, type AppRoute } from './routes';
import type { RouteFocus } from './browserHistory';
import { routeDefinition } from './routeDefinitions';
import { focusRouteDestination } from './routeFocus';
import { canRecoverFocusWithin, isFocusAvailable } from '../ui/plate';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import { Button } from '../ui/Button';

export type RouteView =
  | { readonly kind: 'ready'; readonly content: ReactNode }
  | { readonly kind: 'loading'; readonly message: string }
  | { readonly kind: 'error'; readonly message: string; readonly retry?: () => void };

export interface RouteSurface {
  readonly route: AppRoute;
  readonly documentTitle?: string;
  readonly foreground?: boolean;
  readonly focus?: RouteFocus;
  readonly anchor?: string;
  readonly landmark: Omit<ComponentPropsWithRef<'main'>, 'children' | 'ref'> & {
    readonly id: string;
    readonly ref?: RefObject<HTMLElement | null>;
    readonly 'data-layout'?: string;
  };
}

interface RouteBoundaryProps extends RouteSurface {
  readonly view: RouteView;
}

export function useRouteTitle(route: AppRoute, documentTitle?: string, foreground = true) {
  const title = documentTitle ?? routeDefinition(route).title;
  useDocumentTitle(
    title,
    !foreground || title === 'inherit' ? 'inherit' : title ? 'task' : 'product',
  );
}

export function isPlainRouteClick(event: MouseEvent<HTMLAnchorElement>): boolean {
  return !(
    event.defaultPrevented ||
    event.button !== 0 ||
    event.metaKey ||
    event.ctrlKey ||
    event.shiftKey ||
    event.altKey
  );
}

export function RouteSkipLink({
  id,
  path,
  frame,
  beforeFocus,
}: {
  readonly id: string;
  readonly path: string;
  readonly frame: React.RefObject<HTMLElement | null>;
  readonly beforeFocus?: () => void;
}) {
  const localPath = path.startsWith('/') && !path.startsWith('//') && !path.includes('\\');
  const search = path === window.location.pathname ? window.location.search : '';
  return (
    <a
      className="frame__skip-link sr-only"
      href={`${localPath ? path + search : ''}#${id}`}
      onClick={(event) => {
        if (!isPlainRouteClick(event)) return;
        const main = frame.current?.querySelector<HTMLElement>(`main#${CSS.escape(id)}`);
        if (!main) return;
        event.preventDefault();
        beforeFocus?.();
        focusRouteDestination(main);
      }}
    >
      Skip to main content
    </a>
  );
}

function fragmentId(anchor: string): string | undefined {
  try {
    return decodeURIComponent(anchor.replace(/^#/, '')) || undefined;
  } catch {
    return undefined;
  }
}

export function RouteBoundary({
  route,
  documentTitle,
  foreground = true,
  focus,
  anchor,
  landmark,
  view,
}: RouteBoundaryProps) {
  const path = routePath(route);
  const fragment = anchor ?? (location.pathname === path ? location.hash : '');
  useRouteTitle(route, documentTitle, foreground);
  const localMain = useRef<HTMLElement>(null);
  const { ref: main = localMain, ...attributes } = landmark;
  const previousForegroundPath = useRef<string | undefined>(undefined);
  useEffect(() => {
    const root = main.current;
    if (!foreground || !root) return;
    const previous = previousForegroundPath.current;
    previousForegroundPath.current = path;
    // A route entry may already have a more specific focus target.
    if (focus === 'preserve' || !canRecoverFocusWithin(root)) return;
    const id = fragmentId(fragment);
    const active = root.ownerDocument.activeElement;
    const tryAnchor = () => {
      if (!id || !canRecoverFocusWithin(root)) return false;
      const destination = root.querySelector<HTMLElement>(`#${CSS.escape(id)}`);
      if (!focusRouteDestination(destination, { preventScroll: true })) return false;
      destination?.scrollIntoView?.({ block: 'start' });
      return true;
    };
    if (tryAnchor()) return;
    const tryHeading = () =>
      focusRouteDestination(
        Array.from(root.querySelectorAll<HTMLElement>('h1, [role="heading"][aria-level="1"]')).find(
          isFocusAvailable,
        ),
      );
    const arriving =
      previous !== path &&
      (previous !== undefined ||
        route.kind === 'not_found' ||
        active !== root.ownerDocument.body) &&
      (active === root ||
        !root.contains(active) ||
        (active instanceof HTMLElement && !isFocusAvailable(active)));
    const awaitingHeading = arriving && !tryHeading();
    if (awaitingHeading) focusRouteDestination(root);
    if (!id && !awaitingHeading) return;

    const document = root.ownerDocument;
    const focusAfterArrival = document.activeElement;
    // A suspended route can reveal its heading without rerendering this boundary.
    // Yield the pending arrival as soon as a user or dialog claims focus elsewhere.
    const stillAtArrival = () =>
      document.activeElement === focusAfterArrival ||
      (awaitingHeading && document.activeElement === document.body);
    const observer = new MutationObserver(() => {
      if (!stillAtArrival() || !canRecoverFocusWithin(root) || (id ? tryAnchor() : tryHeading()))
        stopWaiting();
    });
    const onFocus = () => {
      if (!stillAtArrival()) stopWaiting();
    };
    function stopWaiting() {
      observer.disconnect();
      document.removeEventListener('focusin', onFocus);
    }
    document.addEventListener('focusin', onFocus);
    observer.observe(root, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ['hidden', 'inert', 'style'],
    });
    return stopWaiting;
  }, [path, route.kind, foreground, focus, fragment, main]);

  return (
    <main {...attributes} tabIndex={-1} ref={main}>
      {view.kind === 'ready' ? (
        view.content
      ) : view.kind === 'loading' ? (
        <p role="status">{view.message}</p>
      ) : (
        <section className="console__empty">
          <h1>{view.message}</h1>
          {view.retry ? <Button onClick={view.retry}>Try again</Button> : null}
        </section>
      )}
    </main>
  );
}
