import { useObjectRef } from 'react-aria/useObjectRef';
import { Autocomplete } from 'react-aria-components/Autocomplete';
import { Input as SearchInput } from 'react-aria-components/Input';
import { TextField } from 'react-aria-components/TextField';
import {
  Button as SelectButton,
  ListBox,
  ListBoxItem,
  Select,
  SelectStateContext,
  SelectValue,
} from 'react-aria-components/Select';
import {
  useContext,
  useRef,
  useState,
  type ComponentPropsWithRef,
  type ReactNode,
  type Ref,
} from 'react';
import { AsyncStatus } from './AsyncStatus';
import type { ButtonSize } from './Button';
import { IconCheckOutline16, IconChevronDownOutline14 } from './icons';
import { PickerPopup } from './PickerPopup';
import { usePresenceExiting } from './Presence';
import { focusElement } from './focus/focusElement';
import type { FieldBinding } from './forms/FormField';
import './Button.css';
import './Input.css';
import './OverlayMotion.css';
import './Picker.css';

export interface PickerOption<Value extends string> {
  readonly value: Value;
  readonly label: string;
  /** Why this cannot be chosen. Disabled, never removed. */
  readonly unavailable?: string;
}

interface PickerProps<Value extends string> {
  readonly searchable?: boolean;
  readonly wrapOptionLabels?: boolean;
  readonly includeValueInName?: boolean;
  readonly anchorRef?: Ref<HTMLButtonElement>;
  /** Names the control for a screen reader, and never drawn by it. */
  readonly label: string;
  readonly value: Value;
  readonly options: readonly PickerOption<Value>[];
  readonly unknownValueLabel?: string;
  readonly onChange: (value: Value) => void;
  readonly disabled?: boolean;
  /** Holds a minimum width so a filter's row does not resize as it changes. */
  readonly filter?: boolean;
  /** Associates the control with a label rendered outside it. */
  readonly id?: string;
  readonly describedBy?: string;
  readonly invalid?: boolean;
  readonly field?: Pick<FieldBinding, 'id' | 'aria-invalid' | 'aria-describedby'>;
  /**
   * A class for placing this picker in its row.
   *
   * Offered so a caller can size it without writing a rule for `.picker`, the
   * primitive's own root — which is how an unrelated selection list came to
   * hand every picker in the product an `overflow-y` it never asked for.
   */
  readonly placement?: string;
  readonly size?: ButtonSize;
}

export function Picker<Value extends string>({
  label,
  value,
  options,
  unknownValueLabel,
  onChange,
  disabled = false,
  filter = false,
  id,
  describedBy,
  invalid,
  field,
  placement,
  size,
  searchable,
  wrapOptionLabels,
  includeValueInName,
  anchorRef,
}: PickerProps<Value>) {
  const ownerExiting = usePresenceExiting();
  const trigger = useObjectRef(anchorRef);
  const popup = useRef<HTMLDivElement>(null);
  const chosen = options.find((option) => option.value === value);
  const invalidField = field ? field['aria-invalid'] : invalid || undefined;
  const visibleValue = chosen?.label ?? unknownValueLabel;
  const Value = includeValueInName ? SelectValue : 'span';
  // Keep unavailable rows keyboard reachable so their reason can be read.
  const disabledOptions = {
    disabledKeys: options
      .filter((option) => option.unavailable !== undefined)
      .map(({ value }) => value),
    disabledBehavior: 'selection' as const,
  };
  const choices = (
    <ListBox
      className="picker__list"
      data-wrap-labels={wrapOptionLabels || undefined}
      autoFocus={searchable ? false : undefined}
      shouldFocusWrap
      items={options}
    >
      {(option) => (
        <ListBoxItem
          id={option.value}
          data-id={option.value}
          textValue={option.label}
          className="picker__option"
          render={(domProps) => (
            <div
              {...(domProps as ComponentPropsWithRef<'div'>)}
              aria-disabled={option.unavailable !== undefined || undefined}
            />
          )}
        >
          {({ isSelected }) => (
            <>
              <span className="picker__option-label">
                {option.unavailable === undefined ? (
                  option.label
                ) : (
                  <span className="picker__unavailable">
                    {option.label} <span className="picker__reason">{option.unavailable}</span>
                  </span>
                )}
              </span>
              {isSelected && <IconCheckOutline16 className="picker__check" />}
            </>
          )}
        </ListBoxItem>
      )}
    </ListBox>
  );

  return (
    <Select
      aria-label={label}
      className={[filter ? 'picker--filter' : 'picker', placement].filter(Boolean).join(' ')}
      isDisabled={disabled || ownerExiting}
      isInvalid={invalidField}
      validationBehavior="aria"
      value={value}
      {...disabledOptions}
      onOpenChange={(open) => {
        const button = trigger.current;
        if (
          !open &&
          !ownerExiting &&
          button &&
          popup.current?.contains(button.ownerDocument.activeElement)
        ) {
          // Hand focus back before removing the options so the next key starts at the trigger.
          focusElement(button, { preventScroll: true });
        }
      }}
      onChange={(key) => {
        if (ownerExiting) return;
        const option = options.find(({ value }) => value === key);
        if (option !== undefined && option.unavailable === undefined) onChange(option.value);
      }}
    >
      <SelectButton
        ref={trigger}
        data-wrap-labels={wrapOptionLabels || undefined}
        id={field ? field.id : id}
        aria-describedby={field ? field['aria-describedby'] : describedBy}
        render={(domProps) => (
          <PickerAnchor
            {...domProps}
            aria-invalid={invalidField}
            title={`${label}: ${visibleValue ?? value}`}
          />
        )}
        className={`button button--outline button--${size ?? 'md'} picker__anchor`}
      >
        <Value className="picker__value">{visibleValue ?? ''}</Value>
        <IconChevronDownOutline14 className="picker__caret" />
      </SelectButton>
      <PickerPopup popupRef={popup}>
        {searchable ? (
          <PickerSearch label={label} options={options}>
            {choices}
          </PickerSearch>
        ) : (
          choices
        )}
      </PickerPopup>
    </Select>
  );
}

function PickerAnchor(props: ComponentPropsWithRef<'button'>) {
  const select = useContext(SelectStateContext);
  const enterPressed = useRef(false);

  return (
    <button
      {...props}
      onBlurCapture={() => {
        enterPressed.current = false;
      }}
      onKeyDownCapture={(event) => {
        if (
          !select ||
          event.key !== 'Enter' ||
          event.nativeEvent.isComposing ||
          event.altKey ||
          event.ctrlKey ||
          event.metaKey ||
          event.shiftKey
        )
          return;
        event.preventDefault();
        event.stopPropagation();
        if (!event.repeat) enterPressed.current = true;
      }}
      onKeyUpCapture={(event) => {
        if (event.key !== 'Enter' || !enterPressed.current) return;
        enterPressed.current = false;
        event.preventDefault();
        event.stopPropagation();
        if (!select || event.currentTarget.disabled) return;
        // A refreshed list can push its focused trigger below the scrollport.
        // Reveal it before positioning the popup and moving focus into it.
        if (!select.isOpen) {
          event.currentTarget.scrollIntoView?.({
            block: 'nearest',
            inline: 'nearest',
            behavior: 'instant',
          });
        }
        select.toggle('first');
      }}
    />
  );
}

function matchesSearch(label: string, search: string) {
  return label.toLocaleLowerCase().includes(search.trim().toLocaleLowerCase());
}

function PickerSearch({
  label,
  options,
  children,
}: {
  readonly label: string;
  readonly options: readonly PickerOption<string>[];
  readonly children: ReactNode;
}) {
  const [search, setSearch] = useState('');

  return (
    <Autocomplete
      inputValue={search}
      onInputChange={setSearch}
      filter={matchesSearch}
      disableAutoFocusFirst
    >
      <TextField className="input" aria-label={`Search ${label.toLowerCase()}`}>
        <SearchInput
          autoFocus
          className="input__control"
          placeholder="Search by name"
          maxLength={128}
        />
      </TextField>
      {children}
      {!options.some((option) => matchesSearch(option.label, search)) && (
        <AsyncStatus as="p" live="polite">
          No matching choices.
        </AsyncStatus>
      )}
    </Autocomplete>
  );
}
