import type { ReactNode, Ref } from 'react';
import { ListBox, ListBoxItem } from 'react-aria-components';
import { presenceAttributes } from './Presence';

interface Suggestion {
  readonly id: string;
  readonly text: string;
  readonly content: ReactNode;
  readonly onChoose: () => void;
}

/** Suggestions with virtual focus owned by an external text field. */
export function SuggestionList({
  id,
  label,
  className,
  itemClassName,
  activeId,
  items,
  empty,
  exiting,
  ref,
}: {
  readonly id: string;
  readonly label: string;
  readonly className: string;
  readonly itemClassName: string;
  readonly activeId?: string;
  readonly items: readonly Suggestion[];
  readonly empty: ReactNode;
  readonly exiting: boolean;
  readonly ref: Ref<HTMLDivElement>;
}) {
  return (
    <ListBox
      id={id}
      ref={ref}
      className={className}
      aria-label={label}
      selectionMode="single"
      selectedKeys={activeId === undefined ? [] : [activeId]}
      items={items}
      render={({ children, ...domProps }) => (
        <div
          {...domProps}
          tabIndex={-1}
          style={{ visibility: 'hidden' }}
          {...presenceAttributes(exiting)}
        >
          {children}
          {items.length === 0 && empty}
        </div>
      )}
    >
      {(item) => (
        <ListBoxItem
          id={item.id}
          textValue={item.text}
          className={itemClassName}
          render={(domProps) => {
            if ('href' in domProps) return <a {...domProps} />;
            return (
              <div
                {...domProps}
                tabIndex={-1}
                id={id + '-' + item.id}
                onMouseDown={(event) => {
                  event.preventDefault();
                  domProps.onMouseDown?.(event);
                }}
                onClick={() => {
                  if (!exiting) item.onChoose();
                }}
              />
            );
          }}
        >
          {item.content}
        </ListBoxItem>
      )}
    </ListBox>
  );
}
