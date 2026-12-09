export interface NavigationTarget {
  readonly url: string;
  readonly state: unknown;
}

export interface NavigationConfirmation {
  readonly stay: () => void;
  readonly leave: () => void;
}

interface NavigationGuard {
  readonly leaves: (target: NavigationTarget) => boolean;
  readonly showConfirmation: (confirmation: NavigationConfirmation | undefined) => void;
  readonly beforeLeave?: () => void;
  readonly release?: () => void;
}

interface PendingNavigation {
  readonly target: NavigationTarget;
  readonly guards: readonly NavigationGuard[];
  readonly presenter: NavigationGuard;
}

const guards = new Set<NavigationGuard>();
let pending: PendingNavigation | undefined;

function dismiss(request: PendingNavigation) {
  if (pending !== request) return false;
  pending = undefined;
  request.presenter.showConfirmation(undefined);
  return true;
}

export function releaseNavigationGuard() {
  if (pending) dismiss(pending);
  const released = [...guards];
  guards.clear();
  for (const guard of released) guard.release?.();
}

export function registerNavigationGuard(guard: NavigationGuard) {
  guards.add(guard);
  if (pending && guard.leaves(pending.target)) dismiss(pending);
  window.dispatchEvent(new Event('cma:protect-navigation'));
  return () => {
    guards.delete(guard);
    if (pending?.guards.includes(guard)) dismiss(pending);
  };
}

export function needsNavigationConfirmation(target: NavigationTarget) {
  if (pending) return true;
  for (const guard of guards) {
    if (guard.leaves(target)) return true;
  }
  return false;
}

export function requestNavigation(target: NavigationTarget, proceed: () => void) {
  if (pending) return;
  const affected = [...guards].filter((guard) => guard.leaves(target));
  // The latest affected editor can present one decision for all affected editors.
  const presenter = affected.at(-1);
  if (!presenter) {
    proceed();
    return;
  }
  const request = { target, guards: affected, presenter };
  pending = request;
  presenter.showConfirmation({
    stay: () => dismiss(request),
    leave: () => {
      if (!dismiss(request)) return;
      const leaving = [...guards].filter((guard) => guard.leaves(target));
      if (leaving.some((guard) => !affected.includes(guard))) return;
      for (const guard of leaving) guard.beforeLeave?.();
      proceed();
    },
  });
}

/** Imperative links use the mounted router; standalone surfaces use native navigation. */
export function navigateAppPath(path: string) {
  const event = new CustomEvent<string>('cma:route-request', { detail: path, cancelable: true });
  if (window.dispatchEvent(event)) window.location.assign(path);
}
