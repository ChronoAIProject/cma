import { focusTarget, restoreOpenerFocus } from '../ui/focus';
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ComponentProps,
} from 'react';
import { AppFrame } from '../shell/AppFrame';
import { DeliverablePreviewContext, type DeliverableSelection } from './previewSelection';
import { DeliverablePreview } from './DeliverablePreview';
import styles from './DeliverablePreview.module.css';

type ConversationScroll = { readonly element: HTMLElement; readonly top: number };

function restoreConversationScroll({ element, top }: ConversationScroll) {
  const transition = element
    .closest('.frame')
    ?.getAnimations?.()
    .find(
      (animation) =>
        'transitionProperty' in animation &&
        animation.transitionProperty === 'grid-template-columns',
    );
  if (!transition) {
    element.scrollTop = top;
    return;
  }

  const overflowAnchor = element.style.overflowAnchor;
  element.style.overflowAnchor = 'none';
  element.scrollTop = top;
  let active = true;
  const restoreAnchoring = () => {
    if (!active) return;
    active = false;
    element.style.overflowAnchor = overflowAnchor;
  };
  void transition.finished.then(restoreAnchoring, restoreAnchoring);
  return restoreAnchoring;
}

export function DeliverablePreviewFrame({
  previewScope,
  onPreviewOpen,
  ...props
}: ComponentProps<typeof AppFrame> & {
  readonly previewScope?: string;
  readonly onPreviewOpen: () => void;
}) {
  const [selected, setSelected] = useState<DeliverableSelection>();
  const [opening, setOpening] = useState(0);
  const activeOpening = useRef<{ selected: DeliverableSelection; opening: number }>(undefined);
  const returnFocus = useRef<HTMLElement | undefined>(undefined);
  const returnScroll = useRef<ConversationScroll | undefined>(undefined);
  useLayoutEffect(() => {
    if (selected) return;
    activeOpening.current = undefined;
    if (!returnFocus.current) return;
    const scroll = returnScroll.current;
    returnScroll.current = undefined;
    const restoreAnchoring = scroll?.element.isConnected
      ? restoreConversationScroll(scroll)
      : undefined;
    focusTarget(returnFocus.current, { preventScroll: true });
    if (document.activeElement !== returnFocus.current) restoreOpenerFocus(returnFocus.current);
    returnFocus.current = undefined;
    return restoreAnchoring;
  }, [selected]);
  const [scope, setScope] = useState(previewScope);
  const [detailsOpen, setDetailsOpen] = useState(props.detailsOpen);
  if (scope !== previewScope || detailsOpen !== props.detailsOpen) {
    setScope(previewScope);
    setDetailsOpen(props.detailsOpen);
    if (scope !== previewScope || props.detailsOpen) setSelected(undefined);
  }
  const invalidate = useCallback((access: DeliverableSelection['access'], answerId: string) => {
    setSelected((current) =>
      current?.access === access && current.answerId === answerId ? undefined : current,
    );
  }, []);
  const { onDetailsClose } = props;
  const close = useCallback(() => {
    returnFocus.current = selected?.trigger;
    setSelected(undefined);
    onDetailsClose?.();
  }, [selected, onDetailsClose]);
  const dismissDenied = useCallback(() => {
    if (activeOpening.current?.selected !== selected || activeOpening.current?.opening !== opening)
      return;
    activeOpening.current = undefined;
    close();
  }, [close, opening, selected]);
  useEffect(() => {
    if (!selected) return;
    const escape = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.defaultPrevented) return;
      event.preventDefault();
      close();
    };
    document.addEventListener('keydown', escape);
    return () => document.removeEventListener('keydown', escape);
  }, [selected, close]);
  return (
    <DeliverablePreviewContext.Provider
      value={{
        selected,
        invalidate,
        open: (value) => {
          if (!selected) {
            const element = value.trigger.closest('.agent-surface__conversation');
            returnScroll.current =
              element instanceof HTMLElement ? { element, top: element.scrollTop } : undefined;
          }
          onPreviewOpen();
          const next = (activeOpening.current?.opening ?? opening) + 1;
          activeOpening.current = { selected: value, opening: next };
          setOpening(next);
          setSelected(value);
        },
      }}
    >
      <AppFrame
        {...props}
        workspaceDetails={selected !== undefined || props.workspaceDetails}
        compactDetailsOverlay={selected !== undefined || props.compactDetailsOverlay}
        detailsOpen={props.detailsOpen || selected !== undefined}
        onDetailsClose={close}
        details={
          <>
            <div
              className={styles.retained}
              hidden={selected !== undefined}
              inert={selected !== undefined || undefined}
            >
              {props.details}
            </div>
            {selected ? (
              <DeliverablePreview
                key={opening}
                selected={selected}
                onClose={close}
                onDenied={dismissDenied}
              />
            ) : null}
          </>
        }
      />
    </DeliverablePreviewContext.Provider>
  );
}
