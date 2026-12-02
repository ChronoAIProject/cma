import { useContext, useEffect, useRef } from 'react';
import type { ReactNode, Ref, RefObject } from 'react';
import { usePresenceExiting } from './Presence';
import {
  ComboBox as AriaComboBox,
  ComboBoxStateContext,
  Header,
  Input as AriaInput,
  ListBox,
  ListBoxItem,
  ListBoxSection,
  PopoverContext,
  useContextProps,
} from 'react-aria-components';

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
  readonly empty?: ReactNode;
}

export function ComboBox({ inputRef, ...props }: ComboBoxProps) {
  const root = useRef<HTMLDivElement>(null);
  return (
    <AriaComboBox
      ref={root}
      aria-label={props.label}
      className={props.className}
      inputValue={props.query}
      onInputChange={props.onQueryChange}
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
      allowsEmptyCollection={props.commandNavigation}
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
                if (event.key === 'Enter') event.preventDefault();
                if (!props.open || (!props.commandNavigation && !props.options.length)) return;
                onKeyDown?.(event);
              }}
            />
          )}
        />,
      )}
      {props.beforeOptions}
      <InlineOptions {...props} root={root} />
    </AriaComboBox>
  );
}

function InlineOptions({
  root,
  open,
  options,
  groups,
  commandNavigation,
  listLabel,
  listClassName,
  optionClassName,
  groupClassName,
  empty,
  disabled,
}: Omit<ComboBoxProps, 'inputRef'> & { readonly root: RefObject<HTMLDivElement | null> }) {
  const state = useContext(ComboBoxStateContext);
  const exiting = usePresenceExiting();
  const [, popoverRef] = useContextProps({}, null, PopoverContext);
  const visible = open && !disabled && !exiting && (commandNavigation || options.length > 0);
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
    if (visible && !state.isOpen) state.open(commandNavigation ? 'first' : null);
    else if (!visible && state.isOpen) state.close();
    else if (visible && commandNavigation && state.selectionManager.focusedKey == null) {
      const first = options[0];
      if (first) state.selectionManager.setFocusedKey(first.id);
    }
  }, [state, visible, commandNavigation, options]);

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
      render={({ children, onPointerMove, ...domProps }) => (
        <div
          {...domProps}
          onPointerMove={(event) => {
            onPointerMove?.(event);
            if (!state || event.pointerType === 'touch' || !(event.target instanceof Element))
              return;
            const key = event.target.closest('[role="option"]')?.getAttribute('data-key');
            if (key && options.some((option) => option.id === key && !option.disabled)) {
              state.selectionManager.setFocusedKey(key);
            }
          }}
        >
          {children}
          {options.length ? null : empty}
        </div>
      )}
    >
      {groups
        ? groups.map((group) => (
            <ListBoxSection key={group.name} id={group.name}>
              <Header className={groupClassName}>{group.name}</Header>
              {group.options.map(option)}
            </ListBoxSection>
          ))
        : options.map(option)}
    </ListBox>
  );
}
