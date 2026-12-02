import { useEffect, useRef } from 'react';
import type { ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { IconCloseOutline16 } from './icons';
import { Button } from './Button';
import { focusable, usePlateFocus } from './plate';
import { Presence, presenceAttributes, usePresence, usePresenceExiting } from './Presence';
import { PlateExiting, usePlateExiting } from './plate/PlatePresence';
import './Modal.css';

/**
 * The product's one dialog — the shared style contracts
 *
 * Portalled to `document.body`, which is not a detail: an ancestor that
 * establishes a stacking context leaves sticky page chrome floating above the
 * mask, and no z-index on the dialog can reach past it.
 *
 * The focus trap, the return of focus on close and the Escape route are ours
 * rather than the design's — they are the parts nobody notices are missing
 * until a keyboard user is stranded behind a dialog they cannot leave. This
 * repository had two dialog implementations once and one of them trapped
 * nothing, which is why the machinery lives in `plate.tsx` and is called from
 * exactly one place now.
 *
 * **No dialog opens over a dialog.** A surface that must ask something while
 * one is open asks in place of the row's own controls — which is what a
 * destructive confirmation does.
 */

export interface ModalFocusPolicy {
  readonly initial: 'first-control' | 'title' | (() => HTMLElement | null);
  readonly returnTo?: () => HTMLElement | null;
  readonly fallback: () => HTMLElement | null;
}

export interface ModalFocusExtension {
  readonly focus?: ModalFocusPolicy;
}

interface ModalProps extends ModalFocusExtension {
  readonly open: boolean;
  readonly presentation?: 'repository' | 'task';
  readonly onClose: () => void;
  /** The heading, and the dialog's accessible name in every mode. */
  readonly title: string;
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
  /** Preserve an editor's draft while its closed dialog is hidden and inert. */
  readonly keepMounted?: boolean;
  /** Recover focus when changing content removes the current control. */
  readonly recoverFocusOnContentChange?: boolean;
  /** @deprecated Use focus.returnTo for an explicit return policy. */
  readonly getReturnFocus?: () => HTMLElement | null;
  /** @deprecated Use focus.initial with the title policy. */
  readonly focusTitle?: boolean;
  /** A fixed viewport shell with independently scrolling configuration sections. */
  readonly layout?: 'sections';
}

export function Modal({
  open,
  keepMounted = false,
  dismissible = true,
  headless = false,
  ...props
}: ModalProps) {
  const panelRef = useRef<HTMLDivElement>(null);
  const parentExiting = usePlateExiting();
  const content = (
    <ModalBody {...props} dismissible={dismissible} headless={headless} panelRef={panelRef} />
  );
  return keepMounted ? (
    <RetainedModal open={open} content={content} />
  ) : (
    <Presence>{open && !parentExiting ? content : null}</Presence>
  );
}

function RetainedModal({
  open,
  content,
}: {
  readonly open: boolean;
  readonly content: React.ReactElement<React.ComponentProps<typeof ModalBody>>;
}) {
  const presenceExiting = usePresenceExiting();
  const plateExiting = usePlateExiting();
  const parentExiting = presenceExiting || plateExiting;
  const { present, exiting } = usePresence(open && !parentExiting);
  return (
    <ModalBody
      {...content.props}
      hidden={!present}
      data-presence={exiting ? 'exiting' : 'visible'}
    />
  );
}

/**
 * Split from `Modal` so the focus hook runs only while the dialog is open.
 *
 * Hooks cannot be called conditionally, and a trap armed on a closed dialog
 * would steal focus from the page behind it.
 */
const scrollLocks = new WeakMap<HTMLElement, { total: number; previous: string }>();

function ModalBody({
  onClose,
  presentation,
  title,
  description,
  children,
  footer,
  dismissible,
  headless,
  placement,
  panelRef,
  hidden = false,
  recoverFocusOnContentChange = false,
  getReturnFocus,
  focusTitle,
  focus,
  layout,
  'data-presence': presence,
}: Omit<ModalProps, 'open' | 'headless' | 'dismissible'> & {
  readonly headless: boolean;
  readonly dismissible: boolean;
  readonly panelRef: React.RefObject<HTMLDivElement | null>;
  readonly 'data-presence'?: 'visible' | 'exiting';
  readonly hidden?: boolean;
}) {
  const exiting = presence === 'exiting';
  const close = () => {
    if (dismissible && !exiting) onClose();
  };
  const titleRef = useRef<HTMLHeadingElement>(null);
  const initial = focus?.initial ?? (focusTitle ? 'title' : undefined);
  usePlateFocus({
    panelRef,
    onClose: close,
    enabled: !exiting && !hidden,
    layer: 'modal',
    focus: {
      initial:
        initial === 'title'
          ? () => {
              if (headless && import.meta.env.DEV)
                console.error('A headless Modal has no title focus target.');
              return titleRef.current;
            }
          : initial === 'first-control'
            ? () => panelRef.current && (focusable(panelRef.current)[0] ?? panelRef.current)
            : initial,
      returnTo: focus?.returnTo ?? getReturnFocus,
      fallback: focus?.fallback,
    },
    recoverFocusOnContentChange,
  });

  useEffect(() => {
    if (exiting || hidden) return;
    /*
     * The page behind a modal does not scroll. Without this the mask stays
     * put while the page moves under it, which reads as the dialog sliding.
     */
    const body = document.body;
    const lock = scrollLocks.get(body) ?? { total: 0, previous: body.style.overflow };
    scrollLocks.set(body, lock);
    lock.total += 1;
    body.style.overflow = 'hidden';
    return () => {
      lock.total -= 1;
      if (lock.total === 0) {
        body.style.overflow = lock.previous;
        scrollLocks.delete(body);
      }
    };
  }, [exiting, hidden]);

  return createPortal(
    <PlateExiting.Provider value={exiting || hidden}>
      <div
        className="modal"
        data-presentation={presentation}
        role="presentation"
        hidden={hidden}
        {...presenceAttributes(exiting)}
      >
        <div className="modal__mask" aria-hidden="true" onClick={close} />
        <div
          className={['modal__card', placement ?? ''].filter(Boolean).join(' ')}
          data-layout={layout}
          role="dialog"
          aria-modal="true"
          aria-label={title}
          tabIndex={-1}
          ref={panelRef}
        >
          {headless ? (
            children
          ) : (
            <>
              <div className="modal__content">
                <div className="modal__header">
                  <h2
                    className="modal__title"
                    ref={titleRef}
                    tabIndex={initial === 'title' ? -1 : undefined}
                  >
                    {title}
                  </h2>
                  <Button
                    size="sm"
                    placement="modal__close"
                    aria-label="Close"
                    icon={<IconCloseOutline16 size={14} />}
                    disabled={!dismissible}
                    onClick={close}
                  />
                </div>
                {description === undefined || description === '' ? null : (
                  <p className="modal__description">{description}</p>
                )}
                {children === undefined ? null : <div className="modal__body">{children}</div>}
              </div>
              {footer === undefined ? null : <div className="modal__footer">{footer}</div>}
            </>
          )}
        </div>
      </div>
    </PlateExiting.Provider>,
    document.body,
  );
}
