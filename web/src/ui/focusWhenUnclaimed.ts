import { focusTarget } from './focus';

/** A removed or disabled control can leave focus on the document. Leave any new focus alone. */
export function focusWhenUnclaimed(element: HTMLElement | null | undefined): void {
  if (element && element.ownerDocument.activeElement === element.ownerDocument.body)
    focusTarget(element);
}
