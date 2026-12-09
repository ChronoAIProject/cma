import { useCallback, useRef, useState, type ComponentProps } from 'react';
import { focusTarget } from '../../ui/focus';
import type { FileCreateForm } from './FileCreateForm';

type CreationKind = ComponentProps<typeof FileCreateForm>['kind'];

export function useFileCreation() {
  const [create, setCreate] = useState<CreationKind>();
  const [name, setName] = useState('');
  const inputRef = useRef<HTMLInputElement>(null);
  const clearCreation = useCallback(() => {
    setCreate(undefined);
    setName('');
  }, []);
  const openCreation = (kind: CreationKind, guardDraft: (action: () => void) => void) => {
    if (create === kind && inputRef.current) {
      focusTarget(inputRef.current);
      return;
    }
    guardDraft(() => {
      setCreate(kind);
      setName('');
    });
  };
  return { create, name, inputRef, setName, openCreation, clearCreation };
}
