import { focusTarget } from '../ui/focus';

export function restoreComposerFocus(origin: HTMLElement | null) {
  if (!origin?.contains(origin.ownerDocument.activeElement)) return;
  const conversation = origin.closest('[data-active-conversation]');
  const composer = conversation?.querySelector<HTMLTextAreaElement>(
    '.agent-composer textarea:not(:disabled)',
  );
  focusTarget(composer, { preventScroll: true });
}
