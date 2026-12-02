import type {
  HTMLAttributes,
  KeyboardEventHandler,
  FocusEventHandler,
  RefCallback,
  RefObject,
} from 'react';

export interface CollectionItem<K extends string> {
  readonly key: K;
  readonly parent?: K;
  readonly expanded?: boolean;
  readonly disabled?: boolean;
}

interface CollectionCommon<K extends string> {
  readonly id: string;
  readonly rootRef: RefObject<HTMLElement | null>;
  readonly items: readonly CollectionItem<K>[];
  readonly selectedKey?: K;
  readonly active?: boolean;
  readonly onActivate: (key: K) => void;
}

export interface DomCollectionOptions<K extends string> extends CollectionCommon<K> {
  readonly focusMode: 'roving';
  readonly role: 'tree' | 'listbox';
  readonly fallbackRef: RefObject<HTMLElement | null>;
  readonly emptyTabStop?: boolean;
  readonly onExpandedChange?: (key: K, expanded: boolean) => void;
  readonly onOpenActions?: (key: K) => void;
  readonly recoverMissingItem?: (key: K) => boolean;
}

export interface InputCollectionOptions<K extends string> extends CollectionCommon<K> {
  readonly focusMode: 'activedescendant';
  readonly role: 'listbox';
  readonly inputRef: RefObject<HTMLInputElement | null>;
  readonly queryKey: string;
}

export interface CollectionBinding<K extends string> {
  readonly rootProps: HTMLAttributes<HTMLElement>;
  readonly activeKey: K | undefined;
  itemProps(key: K): HTMLAttributes<HTMLElement> & { readonly ref: RefCallback<HTMLElement> };
}

export interface DomCollectionBinding<K extends string> extends CollectionBinding<K> {
  focusItem(key: K): boolean;
  itemElement(key: K): HTMLElement | undefined;
}

export interface InputCollectionBinding<K extends string> extends CollectionBinding<K> {
  readonly inputProps: {
    readonly role: 'combobox';
    readonly 'aria-controls': string;
    readonly 'aria-expanded': boolean;
    readonly 'aria-autocomplete': 'list';
    readonly 'aria-activedescendant': string | undefined;
    readonly onKeyDown: KeyboardEventHandler<HTMLInputElement>;
    readonly onFocus: FocusEventHandler<HTMLInputElement>;
  };
}
