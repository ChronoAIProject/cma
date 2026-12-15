import { createContext } from 'react';
import { isFocusAvailable, recoverFocus } from '../ui/plate';

export const SandboxRuntimeAccess = createContext<
  | {
      readonly disclosure: RuntimeDisclosure;
      readonly revision: number | undefined;
    }
  | undefined
>(undefined);

export class RuntimeDisclosure {
  private proof: { signal: AbortSignal; deadline: number } | undefined;
  private intent: { open: boolean; focused: boolean; deadline: number } | undefined;
  private summary: HTMLElement | undefined;

  verify(signal: AbortSignal, deadline: number) {
    this.proof = { signal, deadline };
  }

  discard = () => {
    this.intent = undefined;
    this.proof = undefined;
  };

  bind = (summary: HTMLElement | null) => {
    if (!summary) return;
    this.summary = summary;
    return () => {
      if (this.summary !== summary) return;
      this.summary = undefined;
      const proof = this.proof;
      if (
        !proof?.signal.aborted ||
        proof.deadline <= Date.now() ||
        summary.closest('[hidden], [inert]') ||
        !(summary.parentElement instanceof HTMLDetailsElement)
      )
        return;
      const active = summary.ownerDocument.activeElement;
      const focused = active === summary;
      if (!focused && active !== summary.ownerDocument.body) return;
      if (summary.parentElement.open || focused)
        this.intent = { open: summary.parentElement.open, focused, deadline: proof.deadline };
    };
  };

  restore({ ready, onMachineTab }: { ready: boolean; onMachineTab: boolean }) {
    const intent = this.intent;
    if (!intent) return false;
    if (
      !onMachineTab ||
      intent.deadline <= Date.now() ||
      document.activeElement !== document.body
    ) {
      this.intent = undefined;
      return false;
    }
    if (!ready) return intent.focused;
    this.intent = undefined;
    const summary = this.summary;
    if (
      !summary ||
      !isFocusAvailable(summary) ||
      summary.ownerDocument.hidden ||
      !(summary.parentElement instanceof HTMLDetailsElement)
    )
      return false;
    summary.parentElement.open = intent.open;
    return intent.focused && recoverFocus(summary, { preventScroll: true });
  }
}
