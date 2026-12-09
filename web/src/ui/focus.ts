/** Returns true when keyboard focus fell back to the document (no active control). */
export function focusLostToDocument(): boolean {
  const active = document.activeElement;
  return active === null || active === document.body || active === document.documentElement;
}

/** Explicit navigation can target a heading or section outside the tab order. */
export function focusTarget(target: HTMLElement | null | undefined, options?: FocusOptions) {
  target?.focus(options);
}
