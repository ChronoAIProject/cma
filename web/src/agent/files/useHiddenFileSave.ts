import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { FileSaveFailure } from '../../data/agentFiles/save';
import { focusTarget } from '../../ui/focus';
import type { AgentComputerObservation } from '../environment/observation';

export function useHiddenFileSave(
  observation: AgentComputerObservation | undefined,
  failure: FileSaveFailure | undefined,
  saveId: string | undefined,
  shown: boolean,
) {
  const editor = useRef<HTMLTextAreaElement>(null);
  const [focusSave, setFocusSave] = useState<string>();
  useLayoutEffect(() => {
    if (failure && saveId)
      return observation?.offerFileSaveRecovery(failure, () => setFocusSave(saveId));
  }, [observation, failure, saveId]);
  useEffect(() => {
    if (!shown || !focusSave || focusSave !== saveId) return;
    const frame = requestAnimationFrame(() => {
      focusTarget(editor.current, { preventScroll: true });
      setFocusSave(undefined);
    });
    return () => cancelAnimationFrame(frame);
  }, [focusSave, saveId, shown]);
  return editor;
}
