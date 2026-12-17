import { ConnectionPanel, useConnectionFacts } from '../studio/ConnectionPanel';
import type { Denied } from '../client';
import { AdmissionFields, SourceAdmissionFields } from '../studio/AdmissionFields';
import { ChannelIdentity } from '../studio/ConnectionPanel';
import { GroupingFields } from '../studio/AgentPanel';
import { ReplyFields } from '../studio/ReplyFields';
import type { EditorFields } from '../studio/StudioFields';
import { records } from './model';
import { ValidationScope } from '../studio/FieldIssues';

export function ChannelPolicyFields(
  props: EditorFields & { part?: 'identity' | 'policy'; retainedAckDelay?: unknown },
) {
  return (
    <>
      {props.part !== 'policy' && <ChannelIdentity {...props} saved={props.part !== 'identity'} />}
      {props.part !== 'identity' && (
        <>
          <GroupingFields {...props} />
          <ReplyFields {...props} />
        </>
      )}
    </>
  );
}

export function SetupPolicy(props: EditorFields) {
  const { value, onChange } = props;
  const sources = records(value.sources);
  return (
    <>
      {value.connection_ref !== undefined ? (
        <AdmissionFields
          path="/connection_admission"
          label="Connection admission"
          value={value.connection_admission}
          restrictNewScope={false}
          onChange={(connection_admission) => onChange({ ...value, connection_admission })}
        />
      ) : (
        sources.map((source, index) => (
          <ValidationScope key={index} value={`/sources/${index}`}>
            <SourceAdmissionFields
              value={source}
              restrictNewScope={false}
              onChange={(next) =>
                onChange({ ...value, sources: sources.map((row, i) => (i === index ? next : row)) })
              }
            />
          </ValidationScope>
        ))
      )}
      <GroupingFields {...props} />
      <ReplyFields {...props} />
    </>
  );
}

export function SourceRowWithFacts({
  denied,
  section,
  sourceCount,
  ...props
}: Omit<Parameters<typeof ConnectionPanel>[0], 'facts' | 'index' | 'saved'> & {
  denied: Denied;
  section: { kind: 'producer'; index: number };
  sourceCount: number;
}) {
  const facts = useConnectionFacts(props.value, true, denied, false);
  return (
    <ConnectionPanel
      {...props}
      index={section.index}
      saved={section.index < sourceCount}
      facts={facts}
    />
  );
}
