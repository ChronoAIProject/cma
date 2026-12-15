import type * as Wire from '@cma/client';
import type {
  AgentProfileContent,
  SandboxProfileContent,
  WorkspaceProfileContent,
} from '../../profiles/client';

export type ContentDecoder<WireContent, Content> = (value: WireContent) => Content;

export const agentContent: {
  readonly decode: ContentDecoder<Wire.AgentProfileContent, AgentProfileContent>;
  readonly encode: (value: AgentProfileContent) => Wire.AgentProfileContent;
} = {
  decode: (value) => ({
    model: value.model,
    thinkingEffort: value.thinking_effort,
    permissionLevel: value.permission_level,
    skills: value.skills,
    systemPrompt: value.system_prompt,
  }),
  encode: (value) => ({
    model: value.model,
    thinking_effort: value.thinkingEffort,
    permission_level: value.permissionLevel,
    skills: value.skills,
    system_prompt: value.systemPrompt,
  }),
};

export const workspaceContent = {
  decode: ((value) => ({
    location: value.location,
    name: value.name,
    setupCommands: value.setup_commands,
    agentProfiles: value.agent_profiles,
  })) satisfies ContentDecoder<Wire.WorkspaceProfileContent, WorkspaceProfileContent>,
};

export const sandboxContent = {
  decode: ((value) => ({
    cpuMillis: value.cpu_millis,
    memoryMib: value.memory_mib,
    nyxidServices: value.nyxid_services,
    agentProvider: value.agent_provider,
    modelAccess: value.model_access,
    maxWorkspaces: value.max_workspaces,
    maxAgentsPerWorkspace: value.max_agents_per_workspace,
    workspaceProfiles: value.workspace_profiles,
    softwareInstallCommands: value.software_install_commands,
    environmentVariables: value.environment_variables,
  })) satisfies ContentDecoder<Wire.SandboxProfileContent, SandboxProfileContent>,
};
