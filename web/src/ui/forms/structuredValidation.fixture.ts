import {
  triggerButtonLabel,
  triggerContent,
  triggerTheme,
} from '../../api-client/trigger-authoring/types';
import {
  ChannelCreateRequestSchema,
  ChannelUpdateRequestSchema,
  SourceRequestSchema,
} from '../../api-client/cmaeg/types/channels';
import { array, optional, record, text } from '../../api-client/schema';
import { blankContent, validateStep } from '../../trigger-publisher/model';
import { botIdMessage } from '../../services/channelForm/connectorValidation';
import { modelNameError } from '../../services/channelForm/profileIdentifiers';
import { channelRequest, newChannelDraft, object } from '../../services/channelForm/model';
import {
  checkSchema,
  validateSubmission,
  validationResult,
  type FormIssue,
} from './structuredValidation';

// These small reference validators demonstrate how each form owner combines
// independent field checks and existing authoring rules. The submission
// validator always invokes the full wire parser.
export const triggerValues = () =>
  triggerContent({
    ...blankContent(),
    presentation: { ...blankContent().presentation, title: 'Example Trigger' },
    quick_messages: [
      { name: 'First', description: 'First description', text: 'First message' },
      { name: 'Second', description: 'Second description', text: 'Second message' },
    ],
  });

export function channelValues() {
  const draft = newChannelDraft('fixture-owner');
  const profile = object(draft.profile);
  draft.name = 'Example Channel';
  draft.profile = { ...profile, model: { ...object(profile.model), model: 'example-model' } };
  draft.sources = [
    { type: 'telegram', bot_id: '101', admission: { type: 'all' } },
    { type: 'telegram', bot_id: '102', admission: { type: 'all' } },
  ];
  return ChannelCreateRequestSchema(channelRequest(draft, { agent_key: 'fixture-value' }));
}

export function triggerContentIssues(values: Record<string, unknown>): FormIssue[] {
  const issues: FormIssue[] = [];
  const presentation = checkSchema(issues, ['presentation'], record, values.presentation);
  const title = checkSchema(issues, ['presentation', 'title'], text, presentation?.title);
  const description = checkSchema(
    issues,
    ['presentation', 'description'],
    text,
    presentation?.description,
  );
  const signupHint = checkSchema(
    issues,
    ['presentation', 'signup_hint'],
    optional(text),
    presentation?.signup_hint,
  );
  checkSchema(
    issues,
    ['presentation', 'button_label'],
    triggerButtonLabel,
    presentation?.button_label,
  );
  checkSchema(issues, ['presentation', 'theme'], triggerTheme, presentation?.theme);
  const firstMessage = checkSchema(issues, ['first_message'], text, values.first_message);
  const messages = checkSchema(
    issues,
    ['quick_messages'],
    optional(array((value) => value)),
    values.quick_messages,
  );
  const quickMessages = Array.from(messages ?? [], (raw, index) => {
    const message = checkSchema(issues, ['quick_messages', index], record, raw);
    return {
      name:
        checkSchema(issues, ['quick_messages', index, 'name'], text, message?.name) ??
        `Message ${index}`,
      description:
        checkSchema(issues, ['quick_messages', index, 'description'], text, message?.description) ??
        'Valid description',
      text:
        checkSchema(issues, ['quick_messages', index, 'text'], text, message?.text) ?? 'Valid text',
    };
  });
  const defaults = triggerValues();
  const step = {
    ...defaults,
    presentation: {
      ...defaults.presentation,
      title: title ?? defaults.presentation.title,
      description: description ?? defaults.presentation.description,
      signup_hint: signupHint,
    },
    first_message: firstMessage ?? defaults.first_message,
    quick_messages: quickMessages,
  };
  // Reuse real authoring constraints on independently checked fields.
  for (const [path, message] of Object.entries(validateStep(2, step, {}))) {
    issues.push({ path: path.split('.'), code: 'authoring', message });
  }
  return issues;
}

export function validateTriggerDraft(values: Record<string, unknown>) {
  return validateSubmission(triggerContent, values, triggerContentIssues(values));
}

export const triggerContentStep = {
  fields: ['presentation', 'first_message', 'quick_messages'],
  validate: (values: Record<string, unknown>) =>
    validationResult(values, triggerContentIssues(values)),
} as const;

export function channelIssues(values: Record<string, unknown>): FormIssue[] {
  const issues: FormIssue[] = [];
  const profile = checkSchema(issues, ['profile'], record, values.profile);
  const model = checkSchema(issues, ['profile', 'model'], record, profile?.model);
  const modelName = checkSchema(issues, ['profile', 'model', 'model'], text, model?.model);
  const modelMessage = modelNameError(modelName);
  if (modelMessage)
    issues.push({ path: ['profile', 'model', 'model'], code: 'authoring', message: modelMessage });
  const sources = checkSchema(
    issues,
    ['sources'],
    array((value) => value),
    values.sources,
  );
  for (const [index, raw] of (sources ?? []).entries()) {
    const source = checkSchema(issues, ['sources', index], record, raw);
    if (!source) continue;
    if (source.type === 'telegram' || source.type === 'discord') {
      const path = ['sources', index, 'bot_id'];
      checkSchema(issues, path, text, source.bot_id);
      const message = botIdMessage(source.bot_id, source.type);
      if (message) issues.push({ path, code: 'authoring', message });
    }
    checkSchema(issues, ['sources', index], SourceRequestSchema, source);
  }
  return issues;
}

export function validateChannelDraft(values: Record<string, unknown>) {
  return validateSubmission(ChannelCreateRequestSchema, values, channelIssues(values));
}

export function validateChannelUpdateDraft(values: Record<string, unknown>) {
  return validateSubmission(ChannelUpdateRequestSchema, values, channelIssues(values));
}
