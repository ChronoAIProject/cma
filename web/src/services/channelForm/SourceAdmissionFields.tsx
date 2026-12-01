import { AdmissionFields } from './AdmissionFields';
import { strings, type Fields } from './model';

export function isMessageSource(type: unknown): boolean {
  return (
    type === 'nyxid_relay' ||
    type === 'telegram' ||
    type === 'discord' ||
    type === 'native_lark' ||
    type === 'whatsapp'
  );
}

export function SourceAdmissionFields({
  value,
  onChange,
  restrictNewScope,
}: {
  value: Fields;
  onChange: (value: Fields) => void;
  restrictNewScope?: boolean;
}) {
  if (!isMessageSource(value.type)) return null;
  const whatsapp = value.type === 'whatsapp';
  return (
    <AdmissionFields
      value={value.admission}
      restrictNewScope={restrictNewScope}
      onChange={(admission) => onChange({ ...value, admission })}
      allowBotMessages={!['discord', 'native_lark', 'whatsapp'].includes(String(value.type))}
      allowReplyToBot={value.type !== 'native_lark' && !whatsapp}
      privateChats={whatsapp && strings(value.group_ids).length === 0}
      allowGroupMentions={!whatsapp}
      requireAllowedSender={value.type === 'native_lark'}
    />
  );
}
