import { useCallback, useRef, useState, type RefObject } from 'react';
import type { FileCreationKind } from './FileCreateForm';
import type { FileToolbarFocus } from './FileToolbar';

export function useFileCreation(toolbar: RefObject<FileToolbarFocus | null>) {
  const [create, setCreate] = useState<FileCreationKind>();
  const [name, setName] = useState('');
  const inputRef = useRef<HTMLInputElement>(null);
  const clearCreation = useCallback(() => {
    setCreate(undefined);
    setName('');
  }, []);
  const openCreation = (kind: FileCreationKind, guardDraft: (action: () => void) => void) => {
    if (create === kind) {
      inputRef.current?.focus();
      return;
    }
    guardDraft(() => {
      setCreate(kind);
      setName('');
    });
  };
  const cancelCreation = () => {
    if (create) toolbar.current?.focusCreationTrigger(create);
    clearCreation();
  };
  return { create, name, setName, inputRef, clearCreation, openCreation, cancelCreation };
}
