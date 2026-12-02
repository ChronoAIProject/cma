import {
  activeControl,
  focusable,
  isFocusAvailable,
  nextAfterAnchor,
  tryFocus,
  type FocusTarget,
} from './focusTargets';

export interface Plate {
  readonly panel: HTMLElement;
  readonly layer: 'drawer' | 'modal';
  readonly close: () => void;
  readonly focus: () => void;
  focusedWithin: boolean;
}

export interface Branch {
  readonly anchor: HTMLElement;
  readonly panel: HTMLElement;
  readonly close: () => void;
  readonly returnTo: FocusTarget;
  focusedWithin: boolean;
}

export interface Disclosure {
  readonly container: HTMLElement;
  readonly close: () => void;
}

interface Stack {
  plates: Plate[];
  branches: Branch[];
  disclosures: Disclosure[];
}

const stacks = new WeakMap<Document, Stack>();

export function capturePlateOpener(document: Document): HTMLElement | null {
  const active = activeControl(document);
  // The commit that mounts a dialog can also hide or remove its menu.
  // Keep the menu trigger as the return target even if its row has lost focus.
  const closingBranch = stacks
    .get(document)
    ?.branches.find(
      (branch) =>
        !isFocusAvailable(branch.panel) &&
        (active ? branch.panel.contains(active) : branch.focusedWithin),
    );
  return closingBranch?.returnTo() ?? active;
}

function topPlate(stack?: Stack) {
  return (
    stack?.plates
      .slice()
      .reverse()
      .find((plate) => plate.layer === 'modal') ?? stack?.plates.at(-1)
  );
}

function contains(stack: Stack, panel: HTMLElement, node: Node): boolean {
  if (panel.contains(node)) return true;
  const branch = stack.branches.find(
    (entry) => entry.panel !== panel && entry.panel.contains(node),
  );
  return branch !== undefined && contains(stack, panel, branch.anchor);
}

export function canRecoverFocusWithin(root: HTMLElement): boolean {
  const stack = stacks.get(root.ownerDocument);
  const top = topPlate(stack);
  return isFocusAvailable(root) && (top === undefined || contains(stack!, top.panel, root));
}

export function plateHasFocus(plate: Plate): boolean {
  const active = activeControl(plate.panel.ownerDocument);
  const stack = stacks.get(plate.panel.ownerDocument);
  return !!active && !!stack && contains(stack, plate.panel, active) && isFocusAvailable(active);
}

function isUnmanagedDialog(stack: Stack, event: KeyboardEvent, top?: Plate) {
  const dialog = event.target instanceof Element ? event.target.closest('[role="dialog"]') : null;
  return (
    dialog &&
    dialog !== top?.panel &&
    !(top && dialog.contains(top.panel)) &&
    !stack.plates.some((plate) => plate.panel === dialog)
  );
}

function activeBranch(stack: Stack, top: Plate | undefined, active: HTMLElement | null) {
  const available = stack.branches.filter(
    (branch) =>
      isFocusAvailable(branch.anchor) &&
      isFocusAvailable(branch.panel) &&
      (!top || contains(stack, top.panel, branch.anchor)),
  );
  const focused = available
    .slice()
    .reverse()
    .find((branch) => active && (branch.panel.contains(active) || branch.anchor.contains(active)));
  return { focused, latest: available.at(-1) };
}

type KeyboardAction = Pick<
  KeyboardEvent,
  'key' | 'defaultPrevented' | 'preventDefault' | 'stopPropagation'
>;

function consume(event: KeyboardAction) {
  event.preventDefault();
  event.stopPropagation();
}

export function dismissOnEscape(event: KeyboardAction, close: () => void): void {
  if (event.key !== 'Escape' || event.defaultPrevented) return;
  consume(event);
  close();
}

function tabFromBranch(stack: Stack, branch: Branch, top: Plate | undefined, event: KeyboardEvent) {
  const root = top?.panel ?? branch.panel.ownerDocument.body;
  const stops = focusable(root).filter(
    (stop) => !stack.branches.some(({ panel }) => panel.contains(stop)),
  );
  const trigger = branch.returnTo();
  const next = nextAfterAnchor(stops, branch.anchor, trigger, event.shiftKey);
  const wrap = event.shiftKey ? stops.at(-1) : stops[0];
  const target = next ?? (top && (wrap ?? root));
  if (target && tryFocus(target)) consume(event);
  else if (top) {
    consume(event);
    tryFocus(root);
  } else {
    // Leave the browser its normal document edge when there is no next stop.
    tryFocus(trigger);
  }
  branch.close();
}

function onKeyDown(document: Document, stack: Stack, event: KeyboardEvent) {
  if (event.defaultPrevented || (event.key !== 'Escape' && event.key !== 'Tab')) return;
  const top = topPlate(stack);
  if (isUnmanagedDialog(stack, event, top)) return;
  const active = activeControl(document);
  const { focused, latest } = activeBranch(stack, top, active);
  if (event.key === 'Escape') {
    const branch = focused ?? latest;
    const disclosure = stack.disclosures
      .slice()
      .reverse()
      .find(
        ({ container }) =>
          isFocusAvailable(container) && (!top || contains(stack, top.panel, container)),
      );
    const close = branch?.close ?? disclosure?.close ?? top?.close;
    if (close) dismissOnEscape(event, close);
    return;
  }
  if (focused) {
    tabFromBranch(stack, focused, top, event);
    return;
  }
  if (!top) return;
  const stops = focusable(top.panel);
  const edge = event.shiftKey ? stops[0] : stops.at(-1);
  if (active === edge || !active || !stops.includes(active)) {
    consume(event);
    tryFocus((event.shiftKey ? stops.at(-1) : stops[0]) ?? top.panel);
  }
}

function register<K extends keyof Stack>(document: Document, kind: K, entry: Stack[K][number]) {
  let stack = stacks.get(document);
  if (!stack) {
    const entries: Stack = { plates: [], branches: [], disclosures: [] };
    const keydown = (event: KeyboardEvent) => onKeyDown(document, entries, event);
    const focusin = (event: FocusEvent) => {
      const target = event.target;
      if (!(target instanceof HTMLElement) || !activeControl(document)) return;
      for (const plate of entries.plates) {
        plate.focusedWithin = contains(entries, plate.panel, target);
      }
      for (const branch of entries.branches) {
        branch.focusedWithin = branch.panel.contains(target);
      }
    };
    document.addEventListener('keydown', keydown);
    document.addEventListener('focusin', focusin);
    stack = entries;
    stacks.set(document, entries);
    cleanup.set(entries, () => {
      document.removeEventListener('keydown', keydown);
      document.removeEventListener('focusin', focusin);
      stacks.delete(document);
    });
  }
  const entries: (Plate | Branch | Disclosure)[] = stack[kind];
  entries.push(entry);
  return {
    stack,
    remove: () => {
      entries.splice(entries.indexOf(entry), 1);
      if (!stack.plates.length && !stack.branches.length && !stack.disclosures.length) {
        cleanup.get(stack)?.();
      }
    },
  };
}

const cleanup = new WeakMap<Stack, () => void>();

export function openPlate(
  plate: Plate,
  returnTo: FocusTarget,
  fallback: FocusTarget,
  replay: boolean,
) {
  const document = plate.panel.ownerDocument;
  const { stack, remove } = register(document, 'plates', plate);
  const active = activeControl(document);
  plate.focusedWithin = !!active && contains(stack, plate.panel, active);
  const branchOwnsFocus = plate.focusedWithin && !plate.panel.contains(active);
  if (topPlate(stack) === plate && !branchOwnsFocus && (!replay || !plateHasFocus(plate))) {
    plate.focus();
  }
  return (restoreFocus: boolean) => {
    const wasTop = topPlate(stack) === plate;
    const focused = activeControl(document);
    const stillInside = !!focused && contains(stack, plate.panel, focused);
    remove();
    if (!restoreFocus || !wasTop || (!stillInside && !plate.focusedWithin)) return;
    if (focused && !stillInside && isFocusAvailable(focused)) return;
    const remaining = topPlate(stack);
    const restore = (target?: HTMLElement | null) =>
      !!target &&
      !plate.panel.contains(target) &&
      (!remaining || contains(stack, remaining.panel, target)) &&
      tryFocus(target);
    if (restore(returnTo()) || restore(fallback())) return;
    remaining?.focus();
  };
}

export function openBranch(branch: Branch) {
  const document = branch.panel.ownerDocument;
  const { stack, remove } = register(document, 'branches', branch);
  branch.focusedWithin = branch.panel.contains(activeControl(document));
  return (restoreFocus: boolean) => {
    const focused = activeControl(document);
    remove();
    if (
      !restoreFocus ||
      !isFocusAvailable(branch.anchor) ||
      (!branch.panel.contains(focused) && (focused || !branch.focusedWithin)) ||
      !canRecoverFocusWithin(branch.anchor)
    )
      return;
    const target = branch.returnTo();
    if (tryFocus(target)) return;
    const remaining = topPlate(stack);
    if (remaining && !plateHasFocus(remaining)) remaining.focus();
  };
}

export function openDisclosure(disclosure: Disclosure) {
  return register(disclosure.container.ownerDocument, 'disclosures', disclosure).remove;
}

export function isTopPlate(plate: Plate) {
  return topPlate(stacks.get(plate.panel.ownerDocument)) === plate;
}
