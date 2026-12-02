import {
  Component,
  Fragment,
  Suspense,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  type ReactNode,
  useState,
  type RefObject,
} from 'react';
import { RouteQueryReset } from '../data/RouteQueryReset';
import { Button } from '../ui/Button';
import { canRecoverFocusWithin, isFocusAvailable } from '../ui/plate';
import { CMA_DOCUMENT_TITLE, DocumentTitleScope } from '../ui/useDocumentTitle';
import { RouteNavigationContext } from './RouteNavigation';
import { routeLabels, routeLoadingLabel } from './routePresentation';
import { routePath, type AppRoute } from './routes';

const headingSelector = 'h1, [role="heading"][aria-level="1"]';

export function RouteLoading({ label }: { readonly label: string }) {
  return (
    <section className="console__empty" role="status">
      {label}
    </section>
  );
}

type RouteErrorProps = {
  readonly children: ReactNode;
  readonly routeKey: string;
  readonly onRetry: () => void;
};

class RouteRenderError extends Component<
  RouteErrorProps,
  { failed: boolean; routeKey: string; attempt: number }
> {
  state = { failed: false, routeKey: this.props.routeKey, attempt: 0 };

  static getDerivedStateFromProps(props: RouteErrorProps, state: RouteRenderError['state']) {
    return props.routeKey === state.routeKey ? null : { failed: false, routeKey: props.routeKey };
  }

  static getDerivedStateFromError() {
    return { failed: true };
  }

  componentDidCatch() {
    // React's error handler receives the original exception. The route diagnostic
    // and the fallback omit route parameters and error payloads.
    console.warn('A route failed to render.');
  }

  render() {
    if (!this.state.failed) {
      return <Fragment key={this.state.attempt}>{this.props.children}</Fragment>;
    }
    return (
      <section className="console__empty" data-route-error>
        <h1>This page couldn’t open</h1>
        <Button
          onClick={() => {
            this.props.onRetry();
            this.setState(({ attempt }) => ({ failed: false, attempt: attempt + 1 }));
          }}
        >
          Retry
        </Button>
      </section>
    );
  }
}

function RouteArrival({
  title,
  active,
  focus,
  managesTitle,
  ready,
  attempt,
}: {
  readonly title: string;
  readonly active: boolean;
  readonly focus: boolean;
  readonly managesTitle: boolean;
  readonly ready: RefObject<HTMLTemplateElement | null>;
  readonly attempt: number;
}) {
  const marker = useRef<HTMLTemplateElement>(null);
  const navigation = useContext(RouteNavigationContext);
  const completed = useRef<{ sequence: number; attempt: number }>(null);
  useEffect(() => {
    const root = marker.current?.parentElement;
    if (
      !active ||
      !root ||
      !navigation ||
      (completed.current?.sequence === navigation.sequence && completed.current.attempt === attempt)
    )
      return;
    const { announce, sequence, restoreFocus } = navigation;
    const initialFocus = document.activeElement;
    let focusMoved = false;
    const recordFocus = (event: FocusEvent) => {
      if (event.target !== initialFocus && event.target !== document.body) focusMoved = true;
    };

    const arrive = () => {
      const error = root.querySelector('[data-route-error]');
      if ((!ready.current || ready.current.style.display === 'none') && !error) return false;
      const heading = focus
        ? Array.from(root.querySelectorAll<HTMLElement>(headingSelector)).find(
            (node) =>
              isFocusAvailable(node) && !node.closest('[role="dialog"], [aria-busy="true"]'),
          )
        : undefined;
      if (!heading && focus) return false;
      const name =
        heading?.getAttribute('aria-label')?.trim() || heading?.textContent?.trim() || title;
      completed.current = { sequence, attempt };
      if (managesTitle && !error) document.title = `${name} · CMA`;
      if (sequence > 0 || attempt > 0) {
        if (!error) announce(sequence, name);
        if (
          heading &&
          focus &&
          !restoreFocus &&
          !focusMoved &&
          canRecoverFocusWithin(heading) &&
          (document.activeElement === initialFocus || document.activeElement === document.body) &&
          (document.activeElement === document.body ||
            !root.contains(document.activeElement) ||
            document.activeElement?.matches('a[href]') ||
            document.activeElement === heading)
        ) {
          if (!heading.hasAttribute('tabindex')) heading.tabIndex = -1;
          heading.focus({ preventScroll: true });
        }
      }
      return true;
    };

    if (arrive()) return;
    document.addEventListener('focusin', recordFocus);
    const observer = new MutationObserver(() => {
      if (arrive()) {
        observer.disconnect();
        document.removeEventListener('focusin', recordFocus);
      }
    });
    observer.observe(root, {
      childList: true,
      subtree: true,
      characterData: true,
      attributes: true,
      attributeFilter: ['hidden', 'inert', 'aria-label', 'aria-busy', 'style'],
    });
    return () => {
      document.removeEventListener('focusin', recordFocus);
      observer.disconnect();
    };
  }, [active, attempt, focus, managesTitle, navigation, ready, title]);
  return <template ref={marker} />;
}

export function RouteBoundary({
  route,
  children,
  fallback,
  focus = true,
  managesTitle = true,
  observeArrival = true,
  title = routeLabels[route.kind],
}: {
  readonly route: AppRoute;
  readonly children: ReactNode;
  readonly fallback?: ReactNode;
  readonly focus?: boolean;
  readonly managesTitle?: boolean;
  readonly observeArrival?: boolean;
  readonly title?: string;
}) {
  const navigation = useContext(RouteNavigationContext);
  const ready = useRef<HTMLTemplateElement>(null);
  const [attempt, setAttempt] = useState(0);
  const routeKey = routePath(route);
  const active = observeArrival && navigation?.path === routeKey;
  useLayoutEffect(() => {
    if (active && managesTitle)
      document.title = route.kind === 'home' ? CMA_DOCUMENT_TITLE : `${title} · CMA`;
  }, [active, managesTitle, route.kind, routeKey, title]);

  return (
    <>
      <RouteQueryReset>
        {({ reset }) => (
          <RouteRenderError
            routeKey={routeKey}
            onRetry={() => {
              reset();
              setAttempt((count) => count + 1);
            }}
          >
            <Suspense fallback={fallback ?? <RouteLoading label={routeLoadingLabel(route)} />}>
              <DocumentTitleScope visible={!navigation || !managesTitle}>
                {children}
              </DocumentTitleScope>
              <template ref={ready} />
            </Suspense>
          </RouteRenderError>
        )}
      </RouteQueryReset>
      <RouteArrival
        active={active}
        attempt={attempt}
        title={title}
        focus={focus}
        managesTitle={managesTitle}
        ready={ready}
      />
    </>
  );
}
