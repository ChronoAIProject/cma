import { parseRoute } from '../routing/router';
import { routePath, type AppRoute } from '../routing/routes';
import { parseTaskPrefill } from '../routing/taskPrefill';

export const billingReturnPath = '/usage?billing_return=1';

const RETURN_TARGET_MAX_LENGTH = 256;
const RETURN_TARGET_SEGMENT = /^[A-Za-z0-9._~-]+$/;

/** Only UI-defined query state may accompany a canonical, unencoded path. */
export function canonicalReturnRoute(value: string): AppRoute | undefined {
  if (
    Array.from(value).some(
      (character) =>
        character.charCodeAt(0) <= 32 ||
        character.charCodeAt(0) >= 127 ||
        character === '#' ||
        character === '\\',
    )
  )
    return;
  const split = value.indexOf('?');
  const path = split < 0 ? value : value.slice(0, split);
  if (path.length > RETURN_TARGET_MAX_LENGTH || !path.startsWith('/')) return;
  if (
    path !== '/' &&
    path
      .slice(1)
      .split('/')
      .some(
        (segment) => segment === '.' || segment === '..' || !RETURN_TARGET_SEGMENT.test(segment),
      )
  )
    return;
  if (split >= 0) {
    const keys = new Set<string>();
    for (const [key] of new URLSearchParams(value.slice(split + 1))) {
      if (
        keys.has(key) ||
        !(
          value === billingReturnPath ||
          (path === '/bots/new' && key === 'setup') ||
          (path.startsWith('/sandboxes/') && key === 'tab')
        )
      )
        return;
      keys.add(key);
    }
  }
  const route = parseRoute(path);
  return route.kind !== 'not_found' && routePath(route) === path ? route : undefined;
}

/** The API returns to these retired pages after sign-in and refuses the others. */
export function restoresRetiredPage(pathname: string): boolean {
  return pathname === '/profiles' || pathname.startsWith('/marketplace');
}

type ReturnTarget =
  { readonly kind: 'restore' | 'fallback'; readonly target: string } | { readonly kind: 'reject' };

export function classifyLoginReturnTarget(value: string): ReturnTarget {
  const prefill = parseTaskPrefill(value);
  return prefill ? { kind: 'restore', target: prefill.returnTo } : classifyReturnTarget(value);
}

export function classifyReturnTarget(value: string): ReturnTarget {
  const route = canonicalReturnRoute(value);
  switch (route?.kind) {
    case 'home':
    case 'agent_manager':
    case 'event_gateway':
    case 'agent':
    case 'sandbox':
    case 'bots':
    case 'bot_new':
    case 'bot':
    case 'triggers':
    case 'trigger':
    case 'trigger_embed':
    case 'public_trigger':
    case 'docs':
    case 'usage':
      return { kind: 'restore', target: value };
    case 'retired_profile':
      return restoresRetiredPage(route.pathname)
        ? { kind: 'restore', target: value }
        : { kind: 'fallback', target: '/agent-manager' };
    case 'agent_share':
      return value.includes('?') ? { kind: 'reject' } : { kind: 'restore', target: value };
    case 'artifacts':
    case 'workspace':
    case 'inventory':
    case 'operations':
      return { kind: 'fallback', target: '/agent-manager' };
    default:
      return { kind: 'reject' };
  }
}
