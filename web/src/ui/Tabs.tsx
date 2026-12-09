import {
  useContext,
  useLayoutEffect,
  useRef,
  type ForwardedRef,
  type ReactNode,
  type RefObject,
} from 'react';
import { useHover } from 'react-aria/useHover';
import { useObjectRef } from 'react-aria/useObjectRef';
import { useTab } from 'react-aria/useTabList';
import { createLeafComponent } from 'react-aria-components/CollectionBuilder';
import {
  type Key,
  TabListStateContext,
  TabList as AriaTabList,
  TabPanel as AriaTabPanel,
  Tabs as AriaTabs,
} from 'react-aria-components/Tabs';
import { observeHorizontalItem } from './revealHorizontalItem';
import { focusElement } from './focus/focusElement';
import { focusLostToDocument } from './focus';

export function resolveTabSelection<Key extends string>(
  selected: string | null,
  available: readonly Key[],
  order: readonly string[],
): Key | undefined {
  const current = available.find((key) => key === selected);
  if (current !== undefined) return current;
  const index = selected === null ? -1 : order.indexOf(selected);
  return (
    available.find((key) => order.indexOf(key) > index) ??
    [...available].reverse().find((key) => order.indexOf(key) < index) ??
    available[0]
  );
}

export function Tabs<Key extends string>({
  selected,
  onSelect,
  className,
  activation,
  order,
  children,
}: {
  readonly selected: Key | null;
  readonly onSelect: (key: Key) => void;
  readonly activation?: 'automatic' | 'manual';
  readonly order?: readonly string[];
  readonly className?: string;
  readonly children: ReactNode;
}) {
  const root = useRef<HTMLDivElement>(null);
  const previousFocus = useRef<HTMLElement | null>(null);
  return (
    <AriaTabs
      ref={root}
      className={className}
      style={className === undefined ? { display: 'contents' } : undefined}
      selectedKey={selected ?? undefined}
      keyboardActivation={activation}
      onSelectionChange={(key) => onSelect(key as Key)}
      render={(props) => (
        <div
          {...props}
          onFocusCapture={(event) => {
            const target = event.target;
            previousFocus.current =
              target instanceof HTMLButtonElement && target.dataset.tabKey !== undefined
                ? target
                : target instanceof HTMLElement
                  ? target.closest<HTMLElement>('[data-tab-panel]')
                  : null;
          }}
          onBlurCapture={(event) => {
            if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget))
              previousFocus.current = null;
          }}
        />
      )}
    >
      <TabSelectionRecovery
        selected={selected}
        onSelect={onSelect}
        order={order}
        root={root}
        previousFocus={previousFocus}
      />
      {children}
    </AriaTabs>
  );
}

function TabSelectionRecovery<Key extends string>({
  selected,
  onSelect,
  order,
  root,
  previousFocus,
}: {
  readonly selected: Key | null;
  readonly onSelect: (key: Key) => void;
  readonly order?: readonly string[];
  readonly root: RefObject<HTMLDivElement | null>;
  readonly previousFocus: RefObject<HTMLElement | null>;
}) {
  const state = useContext(TabListStateContext);
  const previousOrder = useRef<readonly string[]>([]);
  useLayoutEffect(() => {
    if (!state) return;
    const items = Array.from(state.collection);
    const available = items
      .filter((item) => !state.disabledKeys.has(item.key) && !item.props?.isDisabled)
      .map((item) => item.key as Key);
    const priorOrder = previousOrder.current;
    const fallback = resolveTabSelection(selected, available, order ?? priorOrder);
    previousOrder.current = items.map((item) => String(item.key));
    if (fallback === undefined) return;
    const focused = previousFocus.current;
    const panelKey = focused?.dataset.tabPanel;
    const panelUnavailable =
      panelKey !== undefined &&
      priorOrder.includes(panelKey) &&
      !available.some((key) => key === panelKey);
    const tabUnavailable =
      focused instanceof HTMLButtonElement && (!focused.isConnected || focused.disabled);
    if ((panelUnavailable || tabUnavailable) && focusLostToDocument()) {
      const buttons = root.current?.querySelectorAll<HTMLButtonElement>('button[data-tab-key]');
      const next = Array.from(buttons ?? []).find((button) => button.dataset.tabKey === fallback);
      state.selectionManager.setFocusedKey(fallback);
      focusElement(next);
    }
    if (selected !== null && fallback !== selected) onSelect(fallback);
  }, [onSelect, order, previousFocus, root, selected, state]);
  return null;
}

export function TabList({
  label,
  className,
  children,
}: {
  readonly label: string;
  readonly className: string;
  readonly children: ReactNode;
}) {
  return (
    <AriaTabList aria-label={label} className={className}>
      {children}
    </AriaTabList>
  );
}

interface TabProps {
  readonly id: string;
  readonly children: ReactNode;
  readonly onFocus?: (element: HTMLElement) => void;
  readonly onHover?: () => void;
  readonly reveal?: boolean;
  readonly isDisabled?: boolean;
}

// The collection uses the same selection state as the React Aria tab list and
// panels. Using the tab hook here preserves the native button styling contract.
export const Tab = createLeafComponent<unknown, TabProps, HTMLButtonElement>(
  'item',
  function Tab(
    { children, onFocus, onHover, reveal, isDisabled }: TabProps,
    forwardedRef: ForwardedRef<HTMLButtonElement>,
    item: { readonly key: Key },
  ) {
    const ref = useObjectRef(forwardedRef);
    const state = useContext(TabListStateContext);
    if (state === null) throw new Error('Tab requires Tabs.');
    const { tabProps, isSelected } = useTab({ key: item.key, isDisabled }, state, ref);
    const { hoverProps } = useHover({ onHoverStart: onHover, isDisabled });
    useLayoutEffect(() => {
      const button = ref.current;
      const list = button?.parentElement;
      if (reveal && isSelected && list && button) return observeHorizontalItem(list, () => button);
    }, [isSelected, item.key, ref, reveal]);
    return (
      <button
        {...tabProps}
        {...hoverProps}
        ref={ref}
        data-tab-key={item.key}
        type="button"
        disabled={isDisabled}
        onFocus={(event) => {
          tabProps.onFocus?.(event);
          onFocus?.(event.currentTarget);
        }}
      >
        {children}
      </button>
    );
  },
);

export function TabPanel({
  id,
  className,
  keepMounted,
  hidden,
  busy,
  onFocus,
  children,
}: {
  readonly id: string;
  readonly className?: string;
  readonly keepMounted?: boolean;
  readonly hidden?: boolean;
  readonly busy?: boolean;
  readonly onFocus?: (target: EventTarget) => void;
  readonly children: ReactNode;
}) {
  return (
    <AriaTabPanel
      key={id}
      id={id}
      className={className}
      shouldForceMount={keepMounted}
      render={(props, state) => (
        <div
          {...props}
          data-tab-panel={id}
          hidden={hidden || Boolean(state.isInert)}
          aria-busy={busy}
          onFocus={(event) => {
            props.onFocus?.(event);
            onFocus?.(event.target);
          }}
        />
      )}
    >
      {children}
    </AriaTabPanel>
  );
}
