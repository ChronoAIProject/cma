import { createHistory, type HistoryLocation, type RouterHistory } from '@tanstack/react-router';
import { hasShareToken, takeShareToken } from '../state/shareLink';
import { currentPath } from './oldAddresses';

/*
 * The browser's side of the router, and the only module that touches the browser history.
 *
 * The library's own browser history does not fit. On load it erases the state of an entry from
 * an earlier release. It never repeats a change that the browser refuses, and Safari refuses a
 * burst. And while an editor asks about leaving, it shows the address that Back leads to.
 */

export type Fields = Readonly<Record<string, unknown>>;

interface Entry {
  readonly href: string;
  readonly state: Fields;
  /** The place of the entry. Only the distance between two of them means something. */
  readonly index: number;
}

const retryDelay = 300;
/** The browser has come to rest when it has not moved for this long. */
const restDelay = 50;
/** A move that has not arrived by now never does: there is no such entry, or the browser refused. */
const moveLimit = 300;

export const fields = (state: unknown): Fields =>
  state && typeof state === 'object' ? (state as Fields) : {};
const browserHref = () => window.location.pathname + window.location.search + window.location.hash;

function locate(href: string, state: Fields = {}, index = 0): HistoryLocation {
  const [, pathname = '', search = '', hash = ''] = /^([^?#]*)(\?[^#]*)?(#.*)?$/s.exec(href) ?? [];
  return { href, pathname, search, hash, state: { ...state, __TSR_index: index } };
}

export function browserHistoryIndex(): number | undefined {
  const navigation = (window as Window & { navigation?: { currentEntry?: { index: number } } })
    .navigation;
  const index = navigation?.currentEntry?.index;
  return index !== undefined && index >= 0 ? index : undefined;
}

/** What the router has. The browser can be behind while it refuses a change. */
let location = locate('/');
let index = -1;
let browserIndex: number | undefined;
/** What the browser had when this module last read or wrote it. */
let seen: { readonly href: string; readonly state: unknown } | undefined;
let owed: { readonly push: boolean; readonly href: string; readonly state: Fields } | undefined;
let retry: ReturnType<typeof setTimeout> | undefined;
let openedAs = '';
let blockers: ReturnType<RouterHistory['_getBlockers']> = [];

/** Where the browser is being sent. Without a time it is still moving, and is sent when it rests. */
interface Way {
  readonly to: number;
  readonly since?: number;
}

/** A Back that an editor with unsaved work has to agree to: return, ask there, go on. */
type Step =
  | { readonly name: 'still'; readonly way?: undefined }
  | { readonly name: 'returning'; readonly asked: Entry; readonly way: Way }
  /** With a way, the reader pressed Back again while the question is open. */
  | { readonly name: 'asking'; readonly asked: Entry; readonly way?: Way }
  | { readonly name: 'leaving'; readonly way: Way };

/** What the browser can be sent for. */
type Goal =
  { readonly name: 'returning' | 'asking'; readonly asked: Entry } | { readonly name: 'leaving' };

const still: Step = { name: 'still' };
let step: Step = still;
let resting: ReturnType<typeof setTimeout> | undefined;

/** The only place that changes the step. What the step before still waited for ends with it. */
function enter(next: Step) {
  clearTimeout(resting);
  step = next;
}

/** The page that stays behind Your usage. The library shows it as the page of the entry. */
export function behindUsage(href: string, state: Fields): Fields {
  return { __tempLocation: { ...locate(href), state } };
}

/** The address of today, without the token of a share link. */
function clean(address: string) {
  const { pathname, search, hash } = locate(address);
  return currentPath(pathname) + search + (hasShareToken(pathname, hash) ? '' : hash);
}

/** An entry of today. Earlier releases kept the place and the page behind Your usage differently. */
function renew(state: Fields, path: string): Fields {
  const saved = state.usageBackground;
  const own: Fields = Object.fromEntries(
    Object.entries(state).filter(([key]) => key !== 'cmaNavigation' && key !== 'usageBackground'),
  );
  if (path !== '/usage' || own.__tempLocation) return own;
  const returns =
    typeof saved === 'string' && /^\/(?!\/)/.test(saved) && locate(saved).pathname !== path;
  // `usage` marks a page that Back returns to. A link to Your usage has none.
  return returns
    ? { ...own, ...behindUsage(clean(saved), { ...own, usage: true }) }
    : { ...own, ...behindUsage('/agent-manager', {}) };
}

/** The place of the entry the browser is at. The router writes one into each of its entries. */
function place(state: Fields): number {
  if (typeof state.__TSR_index === 'number') return state.__TSR_index;
  const now = browserHistoryIndex();
  // WebKit can report one place for every entry. That says nothing once the address has changed.
  const counts = now !== browserIndex || seen?.href === browserHref();
  if (now !== undefined && browserIndex !== undefined && counts) return index + now - browserIndex;
  const saved = fields(state.cmaNavigation).index;
  // An entry without a place is new: the reader followed a fragment or changed the address.
  return typeof saved === 'number' ? saved : index + 1;
}

/** The entry the browser is at, unchanged. The reader may only pass it. */
function peek(): Entry {
  const state = fields(window.history.state);
  return { href: browserHref(), state, index: place(state) };
}

/**
 * Only for a tab that goes back to the release before the router: with this field, that release
 * asks about unsaved work itself. Without it, Back can do nothing in Firefox. The router never
 * reads it. It goes when no release without the router can be deployed again.
 */
const forOldRelease = () => ({
  cmaNavigation: { session: 'router', index, documentBoundary: true },
});

function write(push: boolean, href: string, state: Fields) {
  clearTimeout(retry);
  try {
    const before: unknown = window.history.state;
    const written = { ...state, ...forOldRelease() };
    window.history[push ? 'pushState' : 'replaceState'](written, '', href);
    // Safari and Firefox throw. Chromium drops the change and says so only in the console.
    if (window.history.state === before) throw new Error('The browser dropped the change.');
    owed = undefined;
  } catch {
    // The router goes on. The browser gets the latest address once it accepts one.
    owed = { push, href, state };
    retry = setTimeout(() => owed && write(owed.push, owed.href, owed.state), retryDelay);
  }
  note();
}

function note() {
  browserIndex = browserHistoryIndex();
  seen = { href: browserHref(), state: window.history.state };
}

/** The address as the router may have it. The token of a share link is taken out and kept. */
export function routerAddress(href: string) {
  const { pathname, hash } = locate(href);
  return { href: clean(href), token: takeShareToken(pathname, hash) };
}

/** Takes the entry the browser is at. An old one is changed in place: Back never meets it again. */
function arrive(entry: Entry) {
  clearTimeout(retry);
  owed = undefined;
  index = entry.index;
  openedAs = locate(entry.href).pathname;
  const { href, token } = routerAddress(entry.href);
  const own = renew(entry.state, locate(href).pathname);
  location = locate(href, { ...own, visit: own.visit ?? crypto.randomUUID() }, index);
  // A token that tab storage refuses stays in the address, or a reload would lose it.
  const kept = token?.kept === false ? entry.href : href;
  if (kept !== entry.href || entry.state.visit === undefined || entry.state.__TSR_index !== index)
    write(false, kept, fields(location.state));
  else note();
}

/** The browser never arrived. There may be no such entry, or it refused. */
const lost = () => step.way?.since !== undefined && performance.now() - step.way.since > moveLimit;

function change(push: boolean, href: string, state: Fields) {
  if (step.way) {
    // The reader has gone on. A move that is still open ends where the browser is.
    enter(still);
    index = peek().index;
  }
  // A new entry that the browser has not accepted yet is replaced, not followed.
  const owesEntry = owed?.push === true;
  if (push && !owesEntry) index += 1;
  const visit = state.visit ?? crypto.randomUUID();
  if (visit !== fields(location.state).visit) openedAs = locate(href).pathname;
  location = locate(href, { ...state, visit }, index);
  write(push || owesEntry, href, fields(location.state));
}

/** One move at a time. While one is on its way, `onPop` goes on when the browser reports it. */
function send(goal: Goal, to: number) {
  const since = lost() ? undefined : step.way?.since;
  enter({ ...goal, way: { to, since: since ?? performance.now() } });
  if (since !== undefined) return;
  const distance = to - peek().index;
  if (distance) window.history.go(distance);
  else reach(peek());
}

function settle(entry: Entry) {
  const distance = entry.index - index;
  arrive(entry);
  history.notify({ type: 'GO', index: distance });
}

/** The browser is where it was sent. */
function reach(entry: Entry) {
  switch (step.name) {
    case 'still':
      return;
    case 'returning':
      return void ask(step.asked);
    case 'asking':
      return enter({ name: 'asking', asked: step.asked });
    case 'leaving':
      enter(still);
      if (entry.index !== index) settle(entry);
      return;
    default:
      return step satisfies never;
  }
}

async function ask(asked: Entry) {
  enter({ name: 'asking', asked });
  const next = clean(asked.href);
  const nextLocation = locate(next, renew(asked.state, locate(next).pathname), asked.index);
  const action = asked.index < index ? 'BACK' : 'FORWARD';
  let blocked = false;
  for (const { blockerFn } of blockers)
    blocked ||= Boolean(await blockerFn({ currentLocation: location, nextLocation, action }));
  // The reader can have gone on without an answer.
  if (step.name !== 'asking' || step.asked !== asked) return;
  send({ name: 'leaving' }, blocked ? index : asked.index);
}

/**
 * The reader pressed Back again while the browser was on its way. An answer at once would cross
 * that move, and Firefox then goes back and forth endlessly.
 */
function rest(goal: Goal, to: number) {
  enter({ ...goal, way: { to } });
  resting = setTimeout(send, restDelay, goal, to);
}

/**
 * The browser has already moved when it reports Back. With unsaved work it is sent back first,
 * so that the address is that of the page that shows while the editor asks.
 */
function onPop() {
  if (owed?.push) index -= 1;
  owed = undefined;
  const entry = peek();
  const stuck = lost();
  if (step.way?.to === entry.index) return reach(entry);
  if (step.way && !stuck) return rest(step, step.way.to);
  if (!blockers.length || entry.index === index) {
    if (step.name !== 'asking') enter(still);
    return settle(entry);
  }
  const open = step.name === 'asking' && step;
  if (!stuck) return send(open || { name: 'returning', asked: entry }, index);
  // The next move could be lost too, so the browser stays where it is while the editor asks.
  if (open) enter({ name: 'asking', asked: open.asked });
  else void ask(entry);
}

/** A fragment can change without a traversal that reports it. */
function onHash() {
  if (!moving() && seen?.href !== browserHref()) onPop();
}

function onUnload(event: BeforeUnloadEvent) {
  const warns = blockers.some(({ enableBeforeUnload: warn = true }) =>
    typeof warn === 'function' ? warn() : warn,
  );
  if (!warns) return;
  event.preventDefault();
  event.returnValue = '';
}

const browser = createHistory({
  getLocation: () => location,
  getLength: () => window.history.length,
  pushState: (href, state) => change(true, href, fields(state)),
  replaceState: (href, state) => change(false, href, fields(state)),
  go: (distance) => window.history.go(distance),
  back: () => window.history.back(),
  forward: () => window.history.forward(),
  createHref: (href) => href,
  getBlockers: () => blockers,
  setBlockers: (next) => {
    blockers = next;
    window[next.length ? 'addEventListener' : 'removeEventListener'](
      'beforeunload',
      onUnload as EventListener,
    );
  },
  notifyOnIndexChange: false,
});

let target = location;

/** The page that a navigation would show. Your usage leaves the page behind it in place. */
export const navigationTarget = () => target.href;

/** The library tells a blocker neither the fragment nor, behind Your usage, the search. */
export const history: RouterHistory = Object.assign(browser, {
  block: (
    (block) => (blocker) =>
      block({
        ...blocker,
        blockerFn: (asked) => {
          const { nextLocation } = asked;
          target = (fields(nextLocation.state).__tempLocation as HistoryLocation) ?? nextLocation;
          return blocker.blockerFn(asked);
        },
      })
  )(browser.block) satisfies RouterHistory['block'],
});

/** The reader asked for another entry, and the router does not have it yet. */
export const moving = () => step.name === 'asking' || (step.way !== undefined && !lost());

/** The browser has the address and the state that the router has. */
export const settled = () => owed === undefined;

/** The path the page was opened with, before the router replaced an old one. */
export const openedPath = () => openedAs;

/** Reads the browser again. Until something listens, it can move without telling the router. */
export function refresh(): void {
  if (seen?.href !== browserHref() || seen.state !== window.history.state) settle(peek());
}

export function listen(): () => void {
  refresh();
  window.addEventListener('popstate', onPop);
  window.addEventListener('hashchange', onHash);
  return () => {
    clearTimeout(retry);
    owed = undefined;
    enter(still);
    window.removeEventListener('popstate', onPop);
    window.removeEventListener('hashchange', onHash);
  };
}

/** Whether the token of a share link is out of the address. The browser can refuse the change. */
export function clearShareToken(): boolean {
  if (window.location.hash) write(owed?.push === true, location.href, fields(location.state));
  return settled();
}

/** The state of the entry a document opens on, before the router reads it. */
export const documentEntry = (): unknown => window.history.state;
export const replaceDocumentEntry = (state: unknown, href: string) =>
  window.history.replaceState(state, '', href);
