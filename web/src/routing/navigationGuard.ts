import type { ShouldBlockFn } from '@tanstack/react-router';
import { navigationTarget } from './history';

/*
 * The editors with unsaved work. An editor only registers here. The one blocker of the router,
 * in `RouterRoot`, asks them before a navigation, Back, Forward and a reload.
 */

export interface NavigationTarget {
  readonly url: string;
  readonly state: unknown;
}

export interface NavigationConfirmation {
  readonly stay: () => void;
  readonly leave: () => void;
}

interface NavigationGuard {
  /** Whether the target discards the work. Behind Your usage the target is the page itself. */
  readonly leaves: (target: NavigationTarget) => boolean;
  readonly showConfirmation: (confirmation: NavigationConfirmation | undefined) => void;
  readonly beforeLeave?: () => void;
  readonly release?: () => void;
}

interface PendingNavigation {
  readonly target: NavigationTarget;
  readonly guards: readonly NavigationGuard[];
  readonly presenter: NavigationGuard;
  readonly stay: () => void;
}

const guards = new Set<NavigationGuard>();
const listeners = new Set<() => void>();
let pending: PendingNavigation | undefined;

function changed() {
  for (const listener of listeners) listener();
}

function close(request: PendingNavigation) {
  if (pending !== request) return false;
  pending = undefined;
  request.presenter.showConfirmation(undefined);
  return true;
}

function dismiss(request: PendingNavigation) {
  if (close(request)) request.stay();
}

export function releaseNavigationGuard() {
  if (pending) dismiss(pending);
  const released = [...guards];
  guards.clear();
  for (const guard of released) guard.release?.();
  changed();
}

export function registerNavigationGuard(guard: NavigationGuard) {
  guards.add(guard);
  if (pending && guard.leaves(pending.target)) dismiss(pending);
  changed();
  return () => {
    guards.delete(guard);
    if (pending?.guards.includes(guard)) dismiss(pending);
    changed();
  };
}

export function subscribeToGuards(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export const hasUnsavedWork = () => guards.size > 0;

export function needsNavigationConfirmation(target: NavigationTarget) {
  if (pending) return true;
  for (const guard of guards) {
    if (guard.leaves(target)) return true;
  }
  return false;
}

/** Asks one question for all editors that the target discards. Another request meanwhile is dropped. */
export function requestNavigation(
  target: NavigationTarget,
  proceed: () => void,
  stay: () => void = () => {},
) {
  if (pending) {
    stay();
    return;
  }
  const affected = [...guards].filter((guard) => guard.leaves(target));
  // The latest affected editor can present one decision for all affected editors.
  const presenter = affected.at(-1);
  if (!presenter) {
    proceed();
    return;
  }
  const request = { target, guards: affected, presenter, stay };
  pending = request;
  presenter.showConfirmation({
    stay: () => dismiss(request),
    leave: () => {
      if (!close(request)) return;
      const leaving = [...guards].filter((guard) => guard.leaves(target));
      if (leaving.some((guard) => !affected.includes(guard))) {
        stay();
        return;
      }
      for (const guard of leaving) guard.beforeLeave?.();
      proceed();
    },
  });
}

/** What the blocker of the router asks: true keeps the reader here. */
export const askEditors: ShouldBlockFn = () => {
  const target = { url: navigationTarget(), state: null };
  if (!needsNavigationConfirmation(target)) return false;
  return new Promise((resolve) =>
    requestNavigation(
      target,
      () => resolve(false),
      () => resolve(true),
    ),
  );
};
