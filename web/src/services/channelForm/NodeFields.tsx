import { AgentPanel, GroupingFields } from '../studio/AgentPanel';
import { ReplyFields } from '../studio/ReplyFields';
import { ConnectionPanel, ChannelIdentity, type Facts } from '../studio/ConnectionPanel';
import { CredentialsFields } from '../studio/CredentialFields';
import { type EditorSection } from './model';
import type { EditorFields } from '../studio/StudioFields';

export function NodeFields({
  value,
  onChange,
  credentials,
  section,
  sourceCount,
  savedCustomExecution,
  retainedAckDelay,
  facts,
}: EditorFields & {
  credentials: EditorFields;
  section: EditorSection;
  sourceCount: number;
  savedCustomExecution?: boolean;
  retainedAckDelay?: unknown;
  facts: Facts;
}) {
  const draft = { value, onChange };
  if (section.kind === 'producer')
    return (
      <ConnectionPanel
        {...draft}
        credentials={credentials}
        index={section.index}
        facts={facts}
        saved={section.index < sourceCount}
        savedCustomExecution={savedCustomExecution}
      />
    );
  if (section.kind === 'consumer')
    return <AgentPanel {...draft} credentials={credentials} create={false} />;
  return (
    <>
      <ChannelIdentity {...draft} saved />
      <GroupingFields {...draft} />
      <ReplyFields {...draft} retainedAckDelay={retainedAckDelay} />
      <CredentialsFields {...credentials} title="Channel HMAC credentials" keys={[]} hmac />
    </>
  );
}
