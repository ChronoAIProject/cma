import type { FormStep } from '../ui/forms/structuredResolver';
import { validationResult, type FormIssue } from '../ui/forms/structuredValidation';
import type { SkillReference } from '../profiles/client';
import { admissionFor, type AdmissionChoice } from './model';

export const effortChoices = ['minimal', 'low', 'medium', 'high', 'x_high'] as const;

export interface BotCreationDraft {
  name: string;
  botId: string;
  repository: string;
  model: string;
  effort: (typeof effortChoices)[number];
  permission: 'guarded' | 'autonomous';
  systemPrompt: string;
  scopes: readonly string[];
  skills: readonly SkillReference[];
  admission: AdmissionChoice;
  senders: string;
  autoFinal: boolean;
  ackSeconds: string;
}

export function validateConsumerConnection(draft: BotCreationDraft, available: boolean) {
  const issues: FormIssue[] = [];
  if (!draft.name.trim() || /\p{Cc}/u.test(draft.name))
    issues.push({ path: ['name'], code: 'name', message: 'Enter a name on one line.' });
  else if (new TextEncoder().encode(draft.name).length > 80)
    issues.push({ path: ['name'], code: 'length', message: 'Use at most 80 bytes for the name.' });
  if (!available)
    issues.push({
      path: ['botId'],
      code: 'connection',
      message: 'Choose an available connection.',
    });
  return validationResult(draft, issues);
}

export function consumerConnectionStep(available: boolean): FormStep<BotCreationDraft> {
  return {
    fields: ['name', 'botId'],
    validate: (draft) => validateConsumerConnection(draft, available),
  };
}

export function validateConsumerPolicy(draft: BotCreationDraft) {
  const issues: FormIssue[] = [];
  const admission = admissionFor(draft.admission, draft.senders);
  const ack = Math.round(Number(draft.ackSeconds) * 1000);
  if (!admission) {
    if (draft.admission === '')
      issues.push({ path: ['admission'], code: 'admission', message: 'Choose a message rule.' });
    else
      issues.push({
        path: ['senders'],
        code: 'senders',
        message: 'Enter valid, unique sender IDs.',
      });
  }
  if (!/^\d+(?:\.\d{1,3})?$/.test(draft.ackSeconds) || !Number.isSafeInteger(ack) || ack > 60_000)
    issues.push({
      path: ['ackSeconds'],
      code: 'acknowledgement',
      message: 'Enter a delay from 0 to 60 seconds with up to three decimal places.',
    });
  return validationResult({ admission, ack }, issues);
}

export const consumerPolicyStep: FormStep<BotCreationDraft> = {
  fields: ['admission', 'senders', 'ackSeconds'],
  validate: validateConsumerPolicy,
};
