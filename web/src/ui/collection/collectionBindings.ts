import type { KeyboardEvent } from 'react';

export function collectionItemId(prefix: string, key: string) {
  // Encoding code points keeps even whitespace, punctuation and Unicode
  // identities distinct without exposing raw application keys as DOM IDs.
  return `${prefix}-item-${Array.from(key, (char) => char.codePointAt(0)!.toString(16)).join('-')}`;
}

export function collectionKey(event: KeyboardEvent, input: boolean) {
  if (event.defaultPrevented || event.nativeEvent.isComposing || event.keyCode === 229) return;
  if (event.altKey || event.ctrlKey || event.metaKey) return;
  if (event.shiftKey && (input || event.key !== 'F10')) return;
  if (!input && event.target instanceof HTMLElement) {
    if (
      event.target.closest(
        'input, textarea, select, [contenteditable]:not([contenteditable="false"])',
      )
    )
      return;
  }
  return event.key;
}
