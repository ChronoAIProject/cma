import { createContext } from 'react';
import type { AnswerDeliverable } from '@cma/client';
import type { AnswerDeliveryAccess } from './answerDeliveries';

export interface DeliverableSelection {
  readonly access: AnswerDeliveryAccess;
  readonly answerId: string;
  readonly item: AnswerDeliverable;
  readonly trigger: HTMLElement;
}

export const DeliverablePreviewContext = createContext<
  | {
      readonly selected?: DeliverableSelection;
      readonly open: (selection: DeliverableSelection) => void;
      readonly invalidate: (access: AnswerDeliveryAccess, answerId: string) => void;
    }
  | undefined
>(undefined);
