/** Returns true when keyboard focus fell back to the document (no active control). */
export function focusLostToDocument(): boolean {
  const active = document.activeElement;
  return active === null || active === document.body || active === document.documentElement;
}

/** Explicit navigation can target a heading or section outside the tab order. */
export function focusTarget(target: HTMLElement | null | undefined, options?: FocusOptions) {
  target?.focus(options);
}

export let movingFocusFromPreview = false;

export function focusFromPreviewFrame(frame: HTMLIFrameElement, target: HTMLElement | null) {
  if (!document.hasFocus() || document.activeElement !== frame) return;
  movingFocusFromPreview = true;
  try {
    focusTarget(target, { preventScroll: true });
  } finally {
    movingFocusFromPreview = false;
  }
}

export function restoreOpenerFocus(target: HTMLElement | null | undefined) {
  if (!target) return;
  const options = { preventScroll: true };
  // Move focus out of an inline iframe before it unmounts. A dialog releases its
  // inert background during teardown, so retry once after that commit.
  focusTarget(target, options);
  if (target.ownerDocument.activeElement !== target)
    requestAnimationFrame(() => focusTarget(target, options));
}
