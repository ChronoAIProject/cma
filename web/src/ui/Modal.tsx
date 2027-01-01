import { useInsertionEffect, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { Dialog, Modal as AriaModal, ModalOverlay } from 'react-aria-components/Modal';
import { Button } from './Button';
import { IconCloseOutline16 } from './icons';
import { useModalFocus } from './plate';
import { PresenceExitingContext, usePresenceExiting } from './Presence';
import './Modal.css';
import './OverlayMotion.css';

interface ModalProps {
  readonly open: boolean;
  readonly presentation?: 'repository' | 'task';
  readonly onClose: () => void;
  /** The heading, and the dialog's accessible name in every mode. */
  readonly title: string;
  readonly closeLabel?: string;
  readonly lang?: string;
  /** A supporting sentence under the title. */
  readonly description?: string;
  readonly children?: ReactNode;
  /** The action row. The primary action goes last. */
  readonly footer?: ReactNode;
  /** Whether Escape, the close key, and the mask may dismiss this dialog. */
  readonly dismissible?: boolean;
  /**
   * Draw the card and nothing else.
   *
   * For a surface whose own header is part of what it is showing. The mask,
   * the card, Escape and the accessible name all remain — only the default
   * header, close key and body padding are dropped.
   */
  readonly headless?: boolean;
  /** Additional surface class; card sizing and placement remain shared. */
  readonly placement?: string;
  readonly bodyPlacement?: string;
  /** Preserve an editor's draft while its closed dialog is hidden and inert. */
  readonly keepMounted?: boolean;
  /** Recover focus when changing content removes the current control. */
  readonly recoverFocusOnContentChange?: boolean;
  /** Focus the standard heading on open without adding it to the Tab order. */
  readonly focusHeadingOnOpen?: boolean;
  /** Return focus to a persistent control when this dialog replaces another. */
  readonly getReturnFocus?: () => HTMLElement | null;
  /** A fixed viewport shell with independently scrolling configuration sections. */
  readonly layout?: 'sections';
}

export function Modal({
  open,
  presentation,
  onClose,
  title,
  closeLabel = 'Close',
  lang,
  description,
  children,
  footer,
  dismissible = true,
  headless = false,
  placement,
  bodyPlacement,
  keepMounted = false,
  recoverFocusOnContentChange = false,
  focusHeadingOnOpen = false,
  getReturnFocus,
  layout,
}: ModalProps) {
  const parentExiting = usePresenceExiting();
  const active = open && !parentExiting;
  const opener = useRef<WeakRef<Element> | null>(null);
  useInsertionEffect(() => {
    // Capture before descendants claim focus, without retaining a removed route.
    if (active && document.activeElement) opener.current = new WeakRef(document.activeElement);
  }, [active]);
  const [hasOpened, setHasOpened] = useState(active);
  if (active && !hasOpened) setHasOpened(true);
  const close = () => {
    if (active && dismissible) onClose();
  };

  return (
    <ModalOverlay
      ref={(element) => {
        element?.toggleAttribute('inert', !active);
        if (active) element?.removeAttribute('aria-hidden');
        else element?.setAttribute('aria-hidden', 'true');
      }}
      isOpen={active}
      isExiting={keepMounted && !active}
      isDismissable={dismissible}
      isKeyboardDismissDisabled={!dismissible}
      onOpenChange={(next) => {
        if (!next) close();
      }}
      data-unopened={hasOpened ? undefined : ''}
      data-retained-closed={keepMounted && !active ? '' : undefined}
      data-presentation={presentation}
    >
      <AriaModal lang={lang}>
        <ModalPanel
          active={active}
          opener={opener}
          restoreOnClose={keepMounted}
          getReturnFocus={getReturnFocus}
          recoverFocusOnContentChange={recoverFocusOnContentChange}
          title={title}
          placement={placement}
          layout={layout}
        >
          {headless ? (
            children
          ) : (
            <>
              <div className="modal__content">
                <div className="modal__header">
                  <h2
                    className="modal__title"
                    tabIndex={focusHeadingOnOpen ? -1 : undefined}
                    data-initial-focus={focusHeadingOnOpen ? 'true' : undefined}
                  >
                    {title}
                  </h2>
                  <Button
                    variant="ghost"
                    size="sm"
                    placement="modal__close"
                    aria-label={closeLabel}
                    icon={<IconCloseOutline16 size={14} />}
                    disabled={!dismissible}
                    onClick={close}
                  />
                </div>
                {description ? <p className="modal__description">{description}</p> : null}
                {children === undefined ? null : (
                  <div className={bodyPlacement ? `modal__body ${bodyPlacement}` : 'modal__body'}>
                    {children}
                  </div>
                )}
              </div>
              {footer === undefined ? null : <div className="modal__footer">{footer}</div>}
            </>
          )}
        </ModalPanel>
      </AriaModal>
    </ModalOverlay>
  );
}

function ModalPanel({
  active,
  opener,
  restoreOnClose,
  getReturnFocus,
  recoverFocusOnContentChange,
  title,
  placement,
  layout,
  children,
}: Pick<ModalProps, 'getReturnFocus' | 'title' | 'placement' | 'layout' | 'children'> & {
  readonly active: boolean;
  readonly opener: React.RefObject<WeakRef<Element> | null>;
  readonly restoreOnClose: boolean;
  readonly recoverFocusOnContentChange: boolean;
}) {
  const panel = useRef<HTMLElement>(null);
  useModalFocus(panel, opener, active, restoreOnClose, getReturnFocus, recoverFocusOnContentChange);
  return (
    <Dialog
      ref={panel}
      aria-label={title}
      className={placement ? `react-aria-Dialog ${placement}` : 'react-aria-Dialog'}
      data-layout={layout}
    >
      <PresenceExitingContext value={!active}>{children}</PresenceExitingContext>
    </Dialog>
  );
}
