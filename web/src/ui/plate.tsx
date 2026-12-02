import type { ReactNode } from 'react';

export { focusable, isFocusAvailable } from './plate/focusTargets';
export { canRecoverFocusWithin } from './plate/stack';
export { useEscapeDismiss, usePlateBranch, usePlateFocus } from './plate/usePlateFocus';
export type { PlateBranchOptions, PlateFocusOptions } from './plate/usePlateFocus';

/**
 * The scrim behind a plate. Click outside the plate to dismiss — written once
 * here; the keyboard route is Escape, which usePlateFocus carries.
 */
export function PlateScrim({
  onClose,
  className,
  children,
}: {
  readonly onClose: () => void;
  readonly className?: string;
  readonly children: ReactNode;
}) {
  return (
    <div
      className={`dialog__scrim${className === undefined ? '' : ` ${className}`}`}
      onClick={(event) => {
        if (event.target === event.currentTarget) {
          onClose();
        }
      }}
    >
      {children}
    </div>
  );
}
