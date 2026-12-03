import { useContext, useEffect, useRef } from 'react';
import type { ReactNode, Ref, RefObject } from 'react';
import { AsyncStatus } from './AsyncStatus';
import { usePresenceExiting } from './Presence';
import { Header } from 'react-aria-components/Header';
import { PopoverContext } from 'react-aria-components/Popover';
import { useContextProps } from 'react-aria-components/slots';
import {
  ComboBox as AriaComboBox,
  ComboBoxStateContext,
  Input as AriaInput,
  ListBox,
  ListBoxItem,
  ListBoxSection,
} from 'react-aria-components/ComboBox';

export interface ComboBoxOption {
  readonly id: string;
  readonly text: string;
  readonly content: ReactNode | ((focused: boolean) => ReactNode);
  readonly disabled?: boolean;
}

export interface ComboBoxGroup {
  readonly name: string;
  readonly options: readonly ComboBoxOption[];
}

interface ComboBoxProps {
  readonly label: string;
  readonly listLabel: string;
  readonly query: string;
  readonly onQueryChange: (query: string) => void;
  readonly onChoose: (id: string) => void;
  readonly options: readonly ComboBoxOption[];
  readonly groups?: readonly ComboBoxGroup[];
  readonly open: boolean;
  readonly onDismiss?: () => void;
  readonly commandNavigation?: boolean;
  readonly disabled?: boolean;
  readonly inputRef?: Ref<HTMLInputElement>;
  readonly inputClassName: string;
  readonly placeholder?: string;
  readonly maxLength?: number;
  readonly className: string;
  readonly listClassName: string;
  readonly optionClassName?: string;
  readonly groupClassName?: string;
  readonly field: (input: ReactNode) => ReactNode;
  readonly beforeOptions?: ReactNode;
  readonly empty?: string;
  readonly emptyClassName?: string;
}

export function ComboBox({ inputRef, ...props }: ComboBoxProps) {
  const root = useRef<HTMLDivElement>(null);
  const movedRef = useRef(false);
  return (
    <AriaComboBox
      ref={root}
      aria-label={props.label}
      className={props.className}
      inputValue={props.query}
      onInputChange={(query) => {
        if (query !== props.query) movedRef.current = false;
        props.onQueryChange(query);
      }}
      selectedKey={null}
      onSelectionChange={(key) => {
        if (
          typeof key === 'string' &&
          props.open &&
          !props.disabled &&
          props.options.some((option) => option.id === key && !option.disabled)
        ) {
          props.onChoose(key);
        }
      }}
      isDisabled={props.disabled}
      allowsCustomValue
      menuTrigger="manual"
      shouldFocusWrap={props.commandNavigation}
      defaultFilter={() => true}
      disabledKeys={props.options.filter((option) => option.disabled).map((option) => option.id)}
    >
      {props.field(
        <AriaInput
          ref={inputRef}
          className={props.inputClassName}
          placeholder={props.placeholder}
          maxLength={props.maxLength}
          render={({ onKeyDown, onBlur, ...inputProps }) => (
            <input
              {...inputProps}
              onBlur={(event) => {
                onBlur?.(event);
                props.onDismiss?.();
              }}
              onKeyDown={(event) => {
                if (event.nativeEvent.isComposing) return;
                // Tab leaves the field without committing its virtually focused option.
                if (event.key === 'Tab') {
                  props.onDismiss?.();
                  return;
                }
                if (event.key === 'Escape') {
                  if (props.onDismiss && props.open) {
                    event.preventDefault();
                    event.stopPropagation();
                    props.onDismiss();
                  }
                  return;
                }
                // Keep text selection and caret movement native.
                const modified = event.shiftKey || event.metaKey || event.ctrlKey || event.altKey;
                if (modified || event.key === 'ArrowLeft' || event.key === 'ArrowRight') return;
                if (!props.commandNavigation && (event.key === 'Home' || event.key === 'End'))
                  return;
                if (event.key === 'Enter') {
                  event.preventDefault();
                  if (!event.currentTarget.getAttribute('aria-activedescendant')) return;
                }
                if (!props.open || !props.options.length) return;
                if (['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key))
                  movedRef.current = true;
                onKeyDown?.(event);
              }}
            />
          )}
        />,
      )}
      {props.beforeOptions}
      <InlineOptions {...props} root={root} movedRef={movedRef} />
      {props.empty !== undefined && (
        <div className={props.options.length ? 'sr-only' : props.listClassName}>
          <AsyncStatus as="p" live="polite" className={props.emptyClassName}>
            {props.options.length ? '' : props.empty}
          </AsyncStatus>
        </div>
      )}
    </AriaComboBox>
  );
}

function InlineOptions({
  root,
  movedRef,
  open,
  options,
  groups,
  commandNavigation,
  listLabel,
  listClassName,
  optionClassName,
  groupClassName,
  disabled,
}: Omit<ComboBoxProps, 'inputRef'> & {
  readonly root: RefObject<HTMLDivElement | null>;
  readonly movedRef: RefObject<boolean>;
}) {
  const state = useContext(ComboBoxStateContext);
  const exiting = usePresenceExiting();
  const [, popoverRef] = useContextProps({}, null, PopoverContext);
  const visible = open && !disabled && !exiting && options.length > 0;
  useEffect(() => {
    // The list is inline in the surrounding plate. Keep its accessible scope
    // alongside the other controls in that plate while RAC manages virtual focus.
    const element = root.current;
    if (element) popoverRef.current = element.closest<HTMLDivElement>('[role="dialog"]') ?? element;
    return () => {
      popoverRef.current = null;
    };
  }, [root, popoverRef]);
  useEffect(() => {
    if (!state) return;
    if (!visible) {
      movedRef.current = false;
      if (state.isOpen) state.close();
      return;
    }
    if (!state.isOpen) {
      state.open(commandNavigation ? 'first' : null);
      return;
    }
    const first = options.find((option) => !option.disabled)?.id;
    const focused = state.selectionManager.focusedKey;
    if (
      commandNavigation &&
      first &&
      state.collection.getItem(first) &&
      focused !== first &&
      (!movedRef.current || focused == null)
    ) {
      // Navigation can arrive after opening the palette. Follow the first row
      // until the user explicitly moves virtual focus.
      state.selectionManager.setFocusedKey(first);
    }
  }, [state, visible, commandNavigation, options, movedRef]);

  // RAC builds its collection in a separate hidden render without state.
  if (state && (!visible || !state.isOpen)) return null;
  const option = (item: ComboBoxOption) => (
    <ListBoxItem
      key={item.id}
      id={item.id}
      textValue={item.text}
      className={optionClassName ?? ''}
      render={
        commandNavigation
          ? (domProps, { isFocused }) => {
              if ('href' in domProps) return <a {...domProps} />;
              return <div {...domProps} aria-selected={isFocused} />;
            }
          : undefined
      }
    >
      {({ isFocused }) =>
        typeof item.content === 'function' ? item.content(isFocused) : item.content
      }
    </ListBoxItem>
  );
  return (
    <ListBox
      aria-label={listLabel}
      aria-labelledby={undefined}
      className={listClassName}
      shouldFocusOnHover={false}
      render={({ children, onPointerMove, ...domProps }) => (
        <div
          {...domProps}
          onPointerMove={(event) => {
            onPointerMove?.(event);
            if (
              !state ||
              event.pointerType === 'touch' ||
              !(event.target instanceof Element) ||
              (event.movementX === 0 && event.movementY === 0)
            )
              return;
            const key = event.target.closest('[role="option"]')?.getAttribute('data-key');
            if (key && options.some((option) => option.id === key && !option.disabled)) {
              movedRef.current = true;
              state.selectionManager.setFocusedKey(key);
            }
          }}
        >
          {children}
        </div>
      )}
    >
      {groups
        ? groups.map((group) => (
            <ListBoxSection key={group.name} id={group.name} aria-label={group.name}>
              <Header className={groupClassName}>{group.name}</Header>
              {group.options.map(option)}
            </ListBoxSection>
          ))
        : options.map(option)}
    </ListBox>
  );
}
