import { DismissButton, Overlay, useOverlay, useOverlayPosition } from 'react-aria';
import { PopoverContext } from 'react-aria-components/Popover';
import { SelectStateContext } from 'react-aria-components/Select';
import { useContext, useLayoutEffect, useRef, type ReactNode } from 'react';

export function PickerPopup({ children }: { readonly children: ReactNode }) {
  const select = useContext(SelectStateContext);
  const context = useContext(PopoverContext);
  const triggerRef = context && 'triggerRef' in context ? context.triggerRef : undefined;

  // Select first renders its children without its state to build the collection.
  if (!select) return children;
  if (!select.isOpen || !triggerRef) return null;

  return (
    <OpenPickerPopup triggerRef={triggerRef} close={select.close}>
      {children}
    </OpenPickerPopup>
  );
}

function OpenPickerPopup({
  triggerRef,
  close,
  children,
}: {
  readonly triggerRef: React.RefObject<Element | null>;
  readonly close: () => void;
  readonly children: ReactNode;
}) {
  const popup = useRef<HTMLDivElement>(null);
  const { overlayProps: interaction } = useOverlay(
    {
      isOpen: true,
      isDismissable: true,
      shouldCloseOnBlur: true,
      onClose: close,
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

  // A modal hides body-level siblings from assistive technology. Give its
  // Picker a portal inside the modal wrapper, outside the scrolling card.
  const modal = triggerRef.current?.closest<HTMLElement>('.react-aria-Modal');
  return (
    <Overlay portalContainer={modal ?? undefined}>
      <div
        {...interaction}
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
