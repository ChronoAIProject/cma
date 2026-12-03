import type { ReactNode, Ref } from 'react';
import { SelectableCollectionContext } from 'react-aria-components/Autocomplete';
import { ListBox, ListBoxItem } from 'react-aria-components/ListBox';
import { presenceAttributes } from './Presence';

interface CommandOption {
  readonly key: string;
  readonly text: string;
  readonly content: ReactNode;
}

/** A suggestion collection controlled by an external text editor's virtual focus. */
export function CommandListBox({
  id,
  label,
  listRef,
  options,
  activeIndex,
  onChoose,
  className,
  optionClassName,
  exiting,
  empty,
}: {
  readonly id: string;
  readonly label: string;
  readonly listRef: Ref<HTMLDivElement>;
  readonly options: readonly CommandOption[];
  readonly activeIndex: number;
  readonly onChoose: (index: number) => void;
  readonly className: string;
  readonly optionClassName: string;
  readonly exiting: boolean;
  readonly empty: ReactNode;
}) {
  if (options.length === 0) {
    return (
      <div
        ref={listRef}
        className={className}
        style={{ visibility: 'hidden' }}
        {...presenceAttributes(exiting)}
      >
        {empty}
      </div>
    );
  }
  return (
    <SelectableCollectionContext value={{ shouldUseVirtualFocus: true, disallowTypeAhead: true }}>
      <ListBox
        id={id}
        ref={listRef}
        aria-label={label}
        className={className}
        style={{ visibility: 'hidden' }}
        selectionMode="none"
        render={(props) => (
          <div {...props} {...presenceAttributes(exiting)} tabIndex={-1}>
            {props.children}
          </div>
        )}
      >
        {options.map((option, index) => (
          <ListBoxItem
            key={option.key}
            id={option.key}
            textValue={option.text}
            className={optionClassName}
            onAction={() => {
              if (!exiting) onChoose(index);
            }}
            render={(props) => {
              if ('href' in props) return <a {...props}>{props.children}</a>;
              return <div {...props} id={`${id}-${index}`} aria-selected={index === activeIndex} />;
            }}
          >
            {option.content}
          </ListBoxItem>
        ))}
      </ListBox>
    </SelectableCollectionContext>
  );
}
