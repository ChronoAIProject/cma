import { useRef } from 'react';
import { recoverFocus } from '../../ui/plate';
import { Button } from '../../ui/Button';
import { Choice, NumberField, Section, StringList, TextField } from './FieldControls';
import { ProfileEnvironment } from './ProfileEnvironment';
import { object, strings } from '../channelForm/model';
import {
  maxMcpServerUrlBytes,
  maxModelIdentifierBytes,
  maxProfileNameBytes,
  maxServiceScopeBytes,
  maxSkillIdBytes,
  maxSkillVersionBytes,
  mcpServerUrlError,
  modelNameError,
  modelServiceError,
  profileNameError,
  queueLifetimeError,
  serviceScopeError,
  skillIdError,
  skillIdPattern,
  skillVersionError,
} from './contracts/profile';
import { AdvancedFields, bind, rows, type EditorFields } from './StudioFields';

export function ProfileFields({
  value,
  onChange,
  immutableIdentity = false,
  guided = false,
}: EditorFields & { immutableIdentity?: boolean; guided?: boolean }) {
  const field = bind({ value, onChange }, '/profile');
  const context = object(value.context);
  const skills = rows(context.skills, field('/context/skills', '').onChange);
  const addServer = useRef<HTMLButtonElement>(null);
  const servers = rows(context.mcp_servers, field('/context/mcp_servers', '').onChange);
  const scope = field('/permission/service_scope', 'Service scope');
  const environment = field('/environment', 'Environment values');
  const name = field('/metadata/name', 'Agent configuration name');
  const model = field('/model/model', 'Model');
  const service = field('/model/service', 'Model service');
  return (
    <>
      <Section title="Agent settings">
        <TextField
          {...name}
          maxLength={maxProfileNameBytes}
          validationMessage={profileNameError(name.value)}
          required
        />
        <TextField {...field('/metadata/description', 'Description')} multiline />
      </Section>
      <Section title="Model and behavior">
        <TextField
          {...model}
          maxLength={maxModelIdentifierBytes}
          validationMessage={modelNameError(model.value, guided)}
          required
        />
        <Choice
          {...field('/model/thinking_effort', 'Thinking effort')}
          options={['minimal', 'low', 'medium', 'high', 'very_high']}
        />
        <Choice
          {...field('/permission/action_mode', 'Permission mode')}
          options={[
            { value: 'guarded', label: 'Ask before sensitive actions' },
            { value: 'autonomous', label: 'Autonomous' },
          ]}
        />
        <TextField {...field('/context/system_prompt', 'System prompt')} multiline />
      </Section>
      <AdvancedFields title="Profile permissions" enabled={guided}>
        <StringList
          {...scope}
          value={strings(scope.value)}
          requiredItems
          itemMaxLength={maxServiceScopeBytes}
          itemValidationMessage={serviceScopeError}
        />
      </AdvancedFields>
      <AdvancedFields title="Advanced Agent identity and queue" enabled={guided}>
        <fieldset className="channel-form-section" disabled={immutableIdentity}>
          <legend>Ownership</legend>
          <TextField {...field('/metadata/provider', 'Profile provider')} required />
          <TextField {...field('/metadata/owner/subject', 'Owner subject')} required />
          <Choice
            {...field('/metadata/owner/kind', 'Owner type')}
            options={['human', 'service_account', 'agent_key', 'organization']}
          />
        </fieldset>
        <NumberField
          {...field('/queue_lifetime_seconds', 'Maximum wait (seconds)', 300)}
          min={1}
          max={86400}
          validationMessage={queueLifetimeError(value.queue_lifetime_seconds)}
          hint="Changes to the queue wait apply to new messages."
        />
      </AdvancedFields>
      <AdvancedFields title="Advanced model connection" enabled={guided}>
        <Choice {...field('/model/access', 'Model access')} options={['managed', 'custom']} />
        <TextField
          {...service}
          maxLength={maxModelIdentifierBytes}
          validationMessage={modelServiceError(service.value)}
          required
        />
        <Choice
          {...field('/model/api_type', 'Model API')}
          options={['responses', 'chat_completions']}
        />
      </AdvancedFields>
      <AdvancedFields title="Advanced Agent tools and environment" enabled={guided}>
        <Section title="Skills" path="/profile/context/skills">
          {skills.items.map((skill, index) => {
            const path = `/context/skills/${index}`;
            const label = `Skill ${index + 1}`;
            const version = field(`${path}/version`, `${label} version`);
            return (
              <Section key={index} title={label}>
                <TextField
                  {...field(`${path}/id`, `${label} ID`)}
                  minLength={1}
                  maxLength={maxSkillIdBytes}
                  pattern={skillIdPattern}
                  validationMessage={skillIdError(skill.id)}
                  required
                />
                <TextField
                  {...version}
                  onChange={(next) => version.onChange(next || undefined)}
                  maxLength={maxSkillVersionBytes}
                  validationMessage={skillVersionError(skill.version)}
                />
                <Button variant="danger" size="sm" onClick={() => skills.remove(index)}>
                  Remove skill {index + 1}
                </Button>
              </Section>
            );
          })}
          <Button
            variant="outline"
            size="sm"
            disabled={skills.items.length >= 32}
            onClick={() => skills.add({ source: 'ornn', id: '' })}
          >
            Add skill
          </Button>
        </Section>
        <Section
          title="MCP servers"
          path="/profile/context/mcp_servers"
          description="The CMA provider retains extra server settings and requires provider support to install them."
        >
          {servers.items.map((server, index) => {
            const path = `/context/mcp_servers/${index}`;
            const label = `Server ${index + 1}`;
            const auth = object(server.auth);
            return (
              <Section key={index} title={`MCP server ${index + 1}`}>
                <TextField
                  {...field(`${path}/url`, `${label} URL`)}
                  type="url"
                  maxLength={maxMcpServerUrlBytes}
                  validationMessage={mcpServerUrlError(server.url)}
                  required
                />
                <Choice
                  {...field(`${path}/auth/type`, `${label} authentication`)}
                  options={['none', 'nyxid_service']}
                  onChange={(type) =>
                    field(`${path}/auth`, '').onChange(
                      type === 'none' ? { type } : { type, slug: '' },
                    )
                  }
                />
                {auth.type === 'nyxid_service' && (
                  <TextField {...field(`${path}/auth/slug`, `${label} service`)} required />
                )}
                <Button
                  variant="danger"
                  size="sm"
                  onClick={() => {
                    if (servers.items.length === 1) recoverFocus(addServer.current);
                    servers.remove(index);
                  }}
                >
                  Remove server {index + 1}
                </Button>
              </Section>
            );
          })}
          <Button
            variant="outline"
            size="sm"
            ref={addServer}
            disabled={servers.items.length >= 8}
            onClick={() => servers.add({ url: '', auth: { type: 'none' } })}
          >
            Add MCP server
          </Button>
        </Section>
        <Section title="Environment" path="/profile/environment">
          {environment.value != null ? (
            <>
              <ProfileEnvironment {...environment} />
              <Button variant="danger" size="sm" onClick={() => environment.onChange(undefined)}>
                Remove environment override
              </Button>
            </>
          ) : (
            <Button variant="outline" size="sm" onClick={() => environment.onChange({})}>
              Add environment settings
            </Button>
          )}
        </Section>
      </AdvancedFields>
    </>
  );
}
