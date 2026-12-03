import { DismissButton, Overlay, useOverlay, useOverlayPosition } from 'react-aria';
import { PopoverContext } from 'react-aria-components/Popover';
import { SelectStateContext } from 'react-aria-components/Select';
import { useContext, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { usePresenceExiting } from './Presence';
import { focusElement } from './focus/focusElement';

export function PickerPopup({ children }: { readonly children: ReactNode }) {
  const select = useContext(SelectStateContext);
  const ownerExiting = usePresenceExiting();
  const context = useContext(PopoverContext);
  const triggerRef = context && 'triggerRef' in context ? context.triggerRef : undefined;
  const [modal, setModal] = useState<HTMLElement | null>();
  useLayoutEffect(() => {
    // Modals hide body-level siblings. Place the list inside the modal
    // wrapper, outside its scrolling card, so its options stay accessible.
    setModal(triggerRef?.current?.closest<HTMLElement>('.react-aria-Modal') ?? null);
  }, [triggerRef]);
  useLayoutEffect(() => {
    // Discard the previous opening so a retained owner can reopen with a closed list.
    if (ownerExiting && select?.isOpen) select.close();
  }, [ownerExiting, select]);

  // Select first renders its children without its state to build the collection.
  if (!select) return children;
  if (ownerExiting || !select.isOpen || !triggerRef || modal === undefined) return null;

  return (
    <OpenPickerPopup triggerRef={triggerRef} close={select.close} modal={modal}>
      {children}
    </OpenPickerPopup>
  );
}

function OpenPickerPopup({
  triggerRef,
  close,
  modal,
  children,
}: {
  readonly triggerRef: React.RefObject<Element | null>;
  readonly close: () => void;
  readonly modal: HTMLElement | null;
  readonly children: ReactNode;
}) {
  const popup = useRef<HTMLDivElement>(null);
  const handlingEscape = useRef(false);
  const { overlayProps: interaction } = useOverlay(
    {
      isOpen: true,
      isDismissable: true,
      shouldCloseOnBlur: true,
      onClose: () => {
        const trigger = triggerRef.current;
        if (
          handlingEscape.current &&
          trigger instanceof HTMLElement &&
          popup.current?.contains(trigger.ownerDocument.activeElement)
        ) {
          // Restore focus before the list unmounts so the next Tab starts at the trigger.
          focusElement(trigger, { preventScroll: true });
        }
        close();
      },
      shouldCloseOnInteractOutside: (element) => !triggerRef.current?.contains(element),
    },
    popup,
  );
  const {
    overlayProps: position,
    placement,
    updatePosition,
  } = useOverlayPosition({
    targetRef: triggerRef,
    overlayRef: popup,
    placement: 'bottom start',
    offset: 8,
    containerPadding: 8,
    onClose: null,
  });

  useLayoutEffect(() => {
    const anchor = triggerRef.current;
    const surface = popup.current;
    const view = anchor?.ownerDocument.defaultView;
    if (!anchor || !surface || !view) return;
    const matchWidth = () => {
      surface.style.setProperty('--trigger-width', `${anchor.getBoundingClientRect().width}px`);
    };
    matchWidth();
    const resize = new ResizeObserver(matchWidth);
    resize.observe(anchor);
    // Scrolling the form moves the anchor without changing its size.
    const moveWithAnchor = (event: Event) => {
      if (event.target instanceof Node && event.target.contains(anchor)) updatePosition();
    };
    view.addEventListener('scroll', moveWithAnchor, true);
    return () => {
      resize.disconnect();
      view.removeEventListener('scroll', moveWithAnchor, true);
    };
  }, [triggerRef, updatePosition]);

  return (
    <Overlay portalContainer={modal ?? undefined}>
      <div
        {...interaction}
        onKeyDown={(event) => {
          handlingEscape.current = event.key === 'Escape';
          try {
            interaction.onKeyDown?.(event);
          } finally {
            handlingEscape.current = false;
          }
        }}
        ref={popup}
        className="picker__popup"
        data-placement={placement}
        data-entering={placement ? true : undefined}
        style={position.style}
      >
        {children}
        <DismissButton onDismiss={close} />
      </div>
    </Overlay>
  );
}
