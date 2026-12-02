import { Autocomplete } from 'react-aria-components/Autocomplete';
import { Input as SearchInput } from 'react-aria-components/Input';
import { TextField } from 'react-aria-components/TextField';
import {
  Button as SelectButton,
  ListBox,
  ListBoxItem,
  Popover,
  Select,
  SelectStateContext,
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
  anchorRef,
}: PickerProps<Value>) {
  const chosen = options.find((option) => option.value === value);
  const invalidField = field ? field['aria-invalid'] : invalid || undefined;
  const visibleValue = chosen?.label ?? unknownValueLabel;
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
      isDisabled={disabled}
      isInvalid={invalidField}
      validationBehavior="aria"
      value={value}
      {...disabledOptions}
      onChange={(key) => {
        const option = options.find(({ value }) => value === key);
        if (option !== undefined && option.unavailable === undefined) onChange(option.value);
      }}
    >
      <SelectButton
        ref={anchorRef}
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
        <span className="picker__value">{visibleValue ?? ''}</span>
        <IconChevronDownOutline14 className="picker__caret" />
      </SelectButton>
      <Popover
        isNonModal
        className="picker__popup"
        aria-label={label}
        offset={8}
        containerPadding={8}
      >
        {searchable ? (
          <PickerSearch label={label} options={options}>
            {choices}
          </PickerSearch>
        ) : (
          choices
        )}
      </Popover>
    </Select>
  );
}

function PickerAnchor(props: ComponentPropsWithRef<'button'>) {
  const select = useContext(SelectStateContext);
  const enterPressed = useRef(false);
  const pendingOpen = useRef<number | undefined>(undefined);
  const cancelPendingOpen = () => {
    if (pendingOpen.current !== undefined) cancelAnimationFrame(pendingOpen.current);
    pendingOpen.current = undefined;
  };

  return (
    <button
      {...props}
      onBlurCapture={() => {
        enterPressed.current = false;
        cancelPendingOpen();
      }}
      onKeyDownCapture={(event) => {
        cancelPendingOpen();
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
        const trigger = event.currentTarget;
        // Focus and step changes can queue an ancestor scroll. Let it settle
        // before the nonmodal popover starts dismissing on scroll.
        pendingOpen.current = requestAnimationFrame(() => {
          pendingOpen.current = requestAnimationFrame(() => {
            pendingOpen.current = undefined;
            if (!trigger.disabled && trigger.ownerDocument.activeElement === trigger)
              select?.toggle('first');
          });
        });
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
