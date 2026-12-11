export interface PaginatedResponse<T> {
  items: T[];
  total: number;
  page: number;
  page_size: number;
}

export interface Project {
  id: string;
  name: string;
  description: string;
  repo_url: string;
  default_branch: string;
  credential_id: string | null;
  git_provider_id?: string | null;
  git_provider_name?: string | null;
  repo_full_name?: string | null;
  has_webhook_secret?: boolean;
  inherit_global_permissions?: boolean;
  created_at: string;
  updated_at: string;
}

export interface LastBuildSummary {
  id: string;
  number: number;
  status: BuildStatus;
  branch: string;
  created_at: string;
  started_at: string | null;
  finished_at: string | null;
}

export interface Pipeline {
  id: string;
  project_id: string;
  name: string;
  definition: PipelineDef;
  version: number;
  created_at: string;
  updated_at: string;
  last_build?: LastBuildSummary | null;
}

export interface PrTriggerConfig {
  enabled?: boolean;
  target_branches?: string[];
}

export interface TriggerConfig {
  branches?: string[];
  branches_ignore?: string[];
  tags?: string[];
  pull_request?: PrTriggerConfig;
  paths?: string[];
  report_commit_status?: boolean;
}

export interface PostHooksDef {
  always?: StepDef[];
  on_success?: StepDef[];
  on_failure?: StepDef[];
}

export interface PipelineDef {
  name: string;
  description?: string;
  triggers?: TriggerConfig;
  params?: ParamDef[];
  env?: Record<string, string>;
  /** 点名构建执行集群。留空则跟随 SunMao 默认构建集群。 */
  build_cluster?: string;
  /** 兼容旧版 environment 字段别名 */
  environment?: string;
  /** 流水线默认容器镜像（供未显式设置 image 的 shell 步骤继承，支持 ${VAR} 变量替换） */
  default_image?: string;
  /** Host 档遇到显式 shell.image 时是否严格拦截（默认 false：仅打印告警并继续） */
  strict_image_runtime?: boolean;
  /** 流水线总超时秒数（可选） */
  timeout_secs?: number;
  steps: StepDef[];
  /** 后置钩子（always / on_success / on_failure） */
  post?: PostHooksDef;
}

export type ParamType = 'string' | 'bool' | 'choice';

export interface ParamDef {
  name: string;
  type?: ParamType;
  default?: string;
  required?: boolean;
  options?: string[];
  description?: string;
}

export type NotificationChannel = 'auto' | 'feishu' | 'dingtalk' | 'wecom' | 'slack' | 'generic';

// 所有 step 共有的可选字段
export interface StepCommon {
  when?: string;
  continue_on_error?: boolean;
  workspace?: boolean;
  parallel_group?: string;
  retries?: number;
  retry_delay_secs?: number;
}

export interface ResourceDef {
  cpu: string;
  memory: string;
  requests_cpu?: string;
  requests_memory?: string;
}

export interface RollingStrategy {
  batch_size?: string;
  pause_between_batches_secs?: number;
  max_failed_hosts?: number;
}

export interface SshArtifact {
  src: string;
  dest: string;
}

export interface SshHooks {
  pre_stop?: string;
  deploy?: string;
  post_start?: string;
}

export interface SshHealthCheck {
  url: string;
  expect_status?: number;
  interval_secs?: number;
  timeout_secs?: number;
}

export type OnFailure = 'rollback' | 'stop' | 'continue';

export interface RollbackDef {
  scope?: 'all' | 'batch';
  script: string;
}

export interface ShellCredentialBinding {
  credential: string;
  env_prefix?: string;
  env?: Record<string, string>;
  field?: string;
  file_env?: string;
  mount_path?: string;
}

export type StepDef =
  | ({ type: 'git_clone'; name: string; url: string; branch?: string; credential?: string } & StepCommon)
  | ({ type: 'kaniko_build' | 'image_build'; name: string; dockerfile: string; context: string; destination: string; registry?: string; credential?: string; resources?: ResourceDef; timeout_secs?: number } & StepCommon)
  | ({ type: 'deploy'; name: string; target_cluster?: string; kubeconfig_credential?: string; namespace: string; deployment: string; image_overrides: { container: string; image: string }[] } & StepCommon)
  | ({ type: 'health_check'; name: string; target_cluster?: string; namespace?: string; deployment?: string; kubeconfig_credential?: string; http_url?: string; timeout_secs?: number; poll_interval_secs?: number } & StepCommon)
  | ({
      type: 'notification';
      name: string;
      url: string;
      channel?: NotificationChannel;
      title?: string;
      message?: string;
      secret?: string;
      payload?: string;
    } & StepCommon)
  | ({ type: 'http_request'; name: string; url: string; method?: string; headers?: Record<string, string>; body?: string; expect_status?: number } & StepCommon)
  | ({ type: 'wait'; name: string; duration_secs: number } & StepCommon)
  | ({
      type: 'shell';
      name: string;
      script: string;
      image?: string;
      kubeconfig_credential?: string;
      registry_credential?: string;
      env?: Record<string, string>;
      credentials?: ShellCredentialBinding[];
      resources?: ResourceDef;
      timeout_secs?: number;
    } & StepCommon)
  | ({
      type: 'manual_approval';
      name: string;
      prompt?: string;
      approvers?: string[];
      timeout_secs?: number;
      notify_url?: string;
      notify_channel?: NotificationChannel;
    } & StepCommon)
  | ({ type: 'ssh_deploy'; name: string; host_group?: string; host_names?: string[]; credential?: string; user?: string; hosts?: string[] | string; strategy?: RollingStrategy; artifact: SshArtifact; hooks?: SshHooks; health_check?: SshHealthCheck; on_failure?: OnFailure; rollback?: RollbackDef } & StepCommon)
    // DSL: 模板渲染（取代 sed -i 变量替换）
    | ({ type: 'render_template'; name: string; template: string; output: string; vars?: Record<string, string> } & StepCommon)
    // DSL: 循环展开（for_each）
    | ({ type: 'for_each'; name: string; items: string; var?: string; steps: StepDef[] } & StepCommon)
    | ({ type: 'print'; name: string; message: string } & StepCommon)
    | ({ type: 'if'; name: string; condition: string; then_steps?: StepDef[]; else_steps?: StepDef[] } & StepCommon)
    | ({ type: 'while'; name: string; condition: string; steps?: StepDef[] } & StepCommon)
    | ({
        type: 'container_deploy';
        name: string;
        target_cluster?: string;
        image: string;
        container_name?: string;
        ports?: string[];
        env?: Record<string, string>;
        volumes?: string[];
        network?: string;
        restart_policy?: 'no' | 'on-failure' | 'always' | 'unless-stopped';
        pull_policy?: 'always' | 'if_not_present' | 'never';
        registry?: string;
        registry_credential?: string;
        extra_args?: string[];
        health_check_secs?: number;
      } & StepCommon)
    | ({
        type: 'helm_deploy';
        name: string;
        action?: 'upgrade' | 'rollback' | 'uninstall' | 'template';
        target_cluster?: string;
        release: string;
        namespace: string;
        chart?: string;
        chart_template?: string;
        helm_repo?: string;
        repo_url?: string;
        version?: string;
        helm_version?: string;
        helm_image?: string;
        values_files?: string[];
        values_inline?: string;
        set?: Record<string, string>;
        set_string?: Record<string, string>;
        set_secrets?: Record<string, string>;
        dependency_update?: boolean;
        kubeconfig_credential?: string;
        registry_credential?: string;
        service_account?: string;
        create_namespace?: boolean;
        atomic?: boolean;
        wait?: boolean;
        dry_run?: boolean;
        keep_history?: boolean;
        revision?: number;
        timeout_secs?: number;
        extra_args?: string[];
        resources?: ResourceDef;
      } & StepCommon);

export type BuildStatus = 'pending' | 'running' | 'success' | 'failed' | 'cancelled' | 'waiting';

export interface Build {
  id: string;
  pipeline_id: string;
  number: number;
  status: BuildStatus;
  branch: string;
  commit_sha: string | null;
  commit_msg: string | null;
  triggered_by: string;
  params?: Record<string, string>;
  started_at: string | null;
  finished_at: string | null;
  created_at: string;
}

export interface BuildStep {
  id: string;
  build_id: string;
  step_name: string;
  step_type: string;
  step_order: number;
  status: string;
  log_output: string;
  metadata?: Record<string, any> | null;
  started_at: string | null;
  finished_at: string | null;
}

export interface PipelineSchedule {
  id: string;
  pipeline_id: string;
  pipeline_name?: string | null;
  name: string;
  cron_expr: string;
  timezone: string;
  branch: string;
  params: Record<string, string>;
  enabled: boolean;
  next_run_at: string | null;
  last_run_at: string | null;
  last_build_id: string | null;
  created_by: string;
  created_at: string;
  updated_at: string;
}

export type CredentialInputType =
  | 'text'
  | 'password'
  | 'textarea'
  | 'select'
  | 'boolean'
  | 'file'
  | 'kv';

export interface CredentialFieldOption {
  value: string;
  label: string;
}

export interface CredentialFieldVisibility {
  field: string;
  values: string[];
}

export interface CredentialFieldDef {
  key: string;
  label: string;
  input_type: CredentialInputType;
  required?: boolean;
  secret?: boolean;
  default?: unknown;
  options?: CredentialFieldOption[];
  placeholder?: string;
  help?: string;
  visible_when?: CredentialFieldVisibility;
  env_name?: string;
  filename_field?: string;
}

export interface CredentialType {
  type_key: string;
  label: string;
  category: 'git' | 'registry' | 'infra' | 'generic' | 'custom' | string;
  tone: string;
  description: string;
  capabilities: string[];
  schema_version: number;
  fields: CredentialFieldDef[];
  injection_defaults?: Record<string, unknown>;
  test_driver?: string | null;
  is_builtin: boolean;
  credential_count: number;
  created_at: string;
  updated_at: string;
}

export interface Credential {
  id: string;
  name: string;
  cred_type: string;
  type_label?: string;
  category?: string;
  tone?: string;
  capabilities?: string[];
  description?: string;
  account_url?: string | null;
  public_key?: string | null;
  field_keys?: string[];
  secret_keys?: string[];
  plain_fields?: Record<string, unknown>;
  scope?: 'global' | 'project';
  project_id?: string | null;
  project_name?: string | null;
  expires_at?: string | null;
  expiring_soon?: boolean;
  last_used_at?: string | null;
  created_at: string;
  updated_at?: string;
}

export interface CredentialReferences {
  credential_id: string;
  credential_name: string;
  projects: { id: string; name: string }[];
  container_clusters: { id: string; name: string }[];
  artifact_registries: { id: string; name: string }[];
  git_providers: { id: string; name: string }[];
  ssh_hosts: { id: string; name: string }[];
  pipelines: { id: string; name: string; project_id: string; project_name: string }[];
}

export interface AssetReferenceItem {
  kind: string;
  id: string;
  name: string;
  detail?: string | null;
}

export interface AssetReferencesResponse {
  resource_type: string;
  resource_id: string;
  resource_name: string;
  references: AssetReferenceItem[];
}

export interface GenerateSshKeyResponse {
  credential: Credential;
  public_key: string;
  install_command: string;
}

export interface TestCredentialResult {
  ok: boolean;
  message: string;
  driver: string;
  details?: Record<string, unknown> | null;
  login?: string | null;
  name?: string | null;
  account_url?: string | null;
  registry?: string | null;
  status_code?: number | null;
  latency_ms?: number | null;
}

export type TestRegistryResult = TestCredentialResult;

export interface ClusterRegistryBindingInput {
  registry_id: string;
  repo_prefix?: string;
  priority?: number;
}

export interface ClusterRegistryBinding {
  registry_id: string;
  registry_name: string;
  registry_kind: string;
  endpoint: string;
  has_credential: boolean;
  credential_name?: string | null;
  repo_prefix: string;
  priority: number;
}

export type ClusterKind = 'in_cluster_kubernetes' | 'kubernetes' | 'docker_host';
export type ClusterAuthMode =
  | 'service_account'
  | 'kubeconfig'
  | 'local'
  | 'none'
  | 'tls'
  | 'ssh'
  | 'ssh_host';
export type ClusterRole = 'build_runner' | 'deploy_target';
export type WorkspaceMode = 'local_hostpath' | 'kube_pvc' | 'object_store';
export type ImageAuthPolicy = 'auto_by_domain' | 'public' | 'local_only' | 'explicit';
export type ImagePullPolicy = 'if_not_present' | 'always' | 'never';
export type RuntimeAdapter =
  | 'auto'
  | 'docker_socket'
  | 'ssh_cli_docker'
  | 'ssh_cli_podman'
  | 'ssh_cli_sudo_docker'
  | 'ssh_cli_sudo_podman';

export interface ImageProfile {
  image_auth_policy?: ImageAuthPolicy;
  pull_policy?: ImagePullPolicy;
  git_clone_image?: string;
  kaniko_image?: string;
  helm_image?: string;
  helm_images?: Record<string, string>;
  default_build_image?: string;
  default_runtime_image?: string;
  image_aliases?: Record<string, string>;
  registry_mirrors?: Record<string, string>;
  required_images?: string[];
}

export interface EnvDiagnosticCheck {
  key: string;
  label: string;
  status: 'ok' | 'warn' | 'fail' | 'skip' | string;
  detail: string;
}

export interface EnvFixCommand {
  title: string;
  command: string;
}

export interface EnvImageCheck {
  image: string;
  resolved_image: string;
  status: 'READY' | 'PULLABLE' | 'ACTION_REQUIRED' | 'SKIPPED' | string;
  credential_name?: string | null;
  detail: string;
  fix_commands?: EnvFixCommand[];
}

export interface EnvDiagnostics {
  remote_user?: string | null;
  remote_groups?: string[];
  target_platform?: string | null;
  detected_runtime?: string | null;
  recommended_adapter?: string | null;
  effective_adapter?: string | null;
  checks?: EnvDiagnosticCheck[];
  image_checks?: EnvImageCheck[];
  fix_commands?: EnvFixCommand[];
}

export interface ContainerCluster {
  id: string;
  name: string;
  kind: ClusterKind;
  description?: string;
  docker_host?: string | null;
  auth_mode?: ClusterAuthMode;
  runtime_adapter?: RuntimeAdapter;
  detected_runtime?: string | null;
  credential_id?: string | null;
  credential_name?: string | null;
  ssh_host_id?: string | null;
  ssh_host_name?: string | null;
  default_registry_id?: string | null;
  default_registry_name?: string | null;
  registries?: ClusterRegistryBinding[];
  roles: ClusterRole[];
  env_tag: string;
  labels?: Record<string, string>;
  allowed_namespaces: string[];
  scope: 'global' | 'project';
  project_id?: string | null;
  project_name?: string | null;
  workspace_mode: WorkspaceMode;
  workspace_config?: Record<string, unknown>;
  image_profile?: ImageProfile | null;
  k8s_namespace?: string | null;
  enabled?: boolean;
  is_default: boolean;
  last_tested_at?: string | null;
  last_test_ok?: boolean | null;
  last_test_message?: string | null;
  last_test_details?: EnvDiagnostics | null;
  created_at: string;
  updated_at?: string;
}

export interface ClusterCapabilities {
  kubernetes: boolean;
  local_docker: boolean;
  has_in_cluster_record: boolean;
  effective_default: string;
  default_tier_description: string;
}

export interface TestContainerClusterResult {
  ok: boolean;
  message: string;
  version?: string | null;
  diagnostics?: EnvDiagnostics | null;
}

export interface ToolchainBaseline {
  build_namespace?: string | null;
  image_pull_secret?: string | null;
  git_image?: string | null;
  kaniko_image?: string | null;
  helm_image?: string | null;
  helm_images?: Record<string, string>;
  default_shell_image?: string | null;
  strict_image_runtime?: boolean | null;
  global_registry_mirrors?: Record<string, string>;
  global_image_aliases?: Record<string, string>;
}

export interface ToolchainFieldSource {
  build_namespace: 'db' | 'nacos' | 'default' | string;
  image_pull_secret: 'db' | 'nacos' | 'default' | string;
  git_image: 'db' | 'nacos' | 'default' | string;
  kaniko_image: 'db' | 'nacos' | 'default' | string;
  helm_image: 'db' | 'nacos' | 'default' | string;
  default_shell_image: 'db' | 'nacos' | 'default' | string;
  strict_image_runtime: 'db' | 'nacos' | 'default' | string;
}

export interface ToolchainHelmVersionOption {
  version: string;
  image: string;
  source: string;
}

export interface ToolchainResponse {
  effective: ToolchainBaseline;
  baseline: ToolchainBaseline;
  nacos_defaults: ToolchainBaseline;
  sources: ToolchainFieldSource;
  helm_version_options: ToolchainHelmVersionOption[];
  updated_by?: string | null;
  updated_at?: string | null;
}

export type ArtifactRegistryKind = 'oci' | 'helm_http';

export interface InlineRegistryCredentialInput {
  name?: string;
  username: string;
  password: string;
}

export interface ArtifactRegistry {
  id: string;
  name: string;
  kind: ArtifactRegistryKind;
  endpoint: string;
  default_namespace: string;
  credential_id?: string | null;
  credential_name?: string | null;
  tls_verify: boolean;
  has_ca_cert: boolean;
  ca_cert?: string | null;
  is_mirror_proxy: boolean;
  mirror_for: string[];
  scope: 'global' | 'project';
  project_id?: string | null;
  project_name?: string | null;
  description: string;
  last_tested_at?: string | null;
  last_test_ok?: boolean | null;
  last_test_message?: string | null;
  last_test_details?: Record<string, unknown> | null;
  created_at: string;
  updated_at: string;
}

export interface TestArtifactRegistryResult {
  ok: boolean;
  message: string;
  kind: string;
  endpoint: string;
  status_code?: number | null;
  latency_ms?: number | null;
  chart_count?: number | null;
}

export interface HelmRepoChartSummary {
  name: string;
  versions: string[];
  latest_version: string;
  app_version?: string | null;
  description?: string | null;
}

export type GitProviderType = 'gitlab' | 'github' | 'gitee' | 'generic';

export interface GitProvider {
  id: string;
  name: string;
  provider: GitProviderType;
  base_url: string;
  api_base_url: string;
  credential_id?: string | null;
  credential_name?: string | null;
  has_webhook_secret: boolean;
  webhook_url: string;
  tls_verify: boolean;
  has_ca_cert: boolean;
  ca_cert?: string | null;
  description: string;
  last_tested_at?: string | null;
  last_test_ok?: boolean | null;
  last_test_message?: string | null;
  last_test_details?: Record<string, unknown> | null;
  created_at: string;
  updated_at: string;
}

export interface TestGitProviderResult {
  ok: boolean;
  message: string;
  provider: string;
  login?: string | null;
  account_url?: string | null;
  status_code?: number | null;
  latency_ms?: number | null;
}

export interface GitRepoSummary {
  full_name: string;
  clone_url: string;
  ssh_url?: string | null;
  default_branch: string;
  private: boolean;
  description?: string | null;
}

export interface SshHost {
  id: string;
  name: string;
  address: string;
  port: number;
  username: string;
  credential_id: string;
  credential_name?: string | null;
  env_tag: string;
  labels: Record<string, string>;
  scope: 'global' | 'project';
  project_id?: string | null;
  project_name?: string | null;
  description: string;
  os_info?: string | null;
  docker_detected: boolean;
  detected_runtime?: string | null;
  last_tested_at?: string | null;
  last_test_ok?: boolean | null;
  last_test_message?: string | null;
  created_at: string;
  updated_at: string;
}

export interface TestSshHostResult {
  ok: boolean;
  message: string;
  os_info?: string | null;
  docker_detected: boolean;
  detected_runtime?: string | null;
  latency_ms?: number | null;
}

export interface SshHostGroupMember {
  host_id: string;
  host_name: string;
  address: string;
  port: number;
  username: string;
  sort_order: number;
  last_test_ok?: boolean | null;
}

export interface SshHostGroup {
  id: string;
  name: string;
  env_tag: string;
  description: string;
  scope: 'global' | 'project';
  project_id?: string | null;
  project_name?: string | null;
  members: SshHostGroupMember[];
  created_at: string;
  updated_at: string;
}

export interface TestSshHostGroupItem {
  host_id: string;
  host_name: string;
  address: string;
  ok: boolean;
  message: string;
  os_info?: string | null;
}

export interface TestSshHostGroupResult {
  ok: boolean;
  message: string;
  total: number;
  passed: number;
  results: TestSshHostGroupItem[];
}

export interface HelmChartVersion {
  id: string;
  chart_id: string;
  version: string;
  files: Record<string, string>;
  changelog: string;
  created_by: string;
  created_at: string;
  is_active: boolean;
}

export interface PrepullImageItemResult {
  image: string;
  resolved_image: string;
  ok: boolean;
  message: string;
}

export interface PrepullImagesResult {
  ok: boolean;
  message: string;
  results: PrepullImageItemResult[];
  diagnostics?: EnvDiagnostics | null;
}

export interface PipelineImageAnalysisItem {
  step_name: string;
  step_type: string;
  role: string;
  dependency_kind: 'static_dependency' | 'dynamic_artifact' | string;
  original_image: string;
  resolved_image: string;
  registry_host?: string | null;
  credential_name?: string | null;
  auth_source?: string | null;
  pull_policy: string;
  status: 'OK' | 'READY' | 'PULLABLE' | 'ACTION_REQUIRED' | 'WARN' | 'BLOCKED' | 'SKIPPED' | string;
  detail: string;
}

export interface PipelineValidateEnvSummary {
  id?: string | null;
  name: string;
  kind: string;
  is_default: boolean;
  enabled: boolean;
  last_test_ok?: boolean | null;
  target_platform?: string | null;
  image_auth_policy: string;
  pull_policy: string;
}

export interface PipelineValidateResult {
  ok: boolean;
  expanded_step_count: number;
  environment?: PipelineValidateEnvSummary | null;
  image_analysis?: PipelineImageAnalysisItem[];
  warnings?: string[];
}

export interface EnvPipelineImageRef {
  image: string;
  resolved_image: string;
  dependency_kind: 'static_dependency' | 'dynamic_artifact' | string;
  credential_name?: string | null;
  pipelines: string[];
  steps: string[];
  cached_status?: string | null;
}

export interface EnvPipelineImagesResult {
  environment_id: string;
  environment_name: string;
  kind: string;
  target_platform?: string | null;
  runtime_adapter: string;
  pipeline_count: number;
  static_images: EnvPipelineImageRef[];
  dynamic_artifacts: EnvPipelineImageRef[];
  offline_export_script: string;
  offline_import_script: string;
}

export type GlobalPermission =
  | 'overall.read'
  | 'user.manage'
  | 'audit.read'
  | 'project.create'
  | 'project.read_all'
  | 'project.manage_all'
  | 'credential.read'
  | 'credential.manage'
  | 'toolchain.read'
  | 'toolchain.manage'
  | 'registry.read'
  | 'registry.manage'
  | 'git_provider.read'
  | 'git_provider.manage'
  | 'cluster.read'
  | 'cluster.manage'
  | 'host.read'
  | 'host.manage'
  | 'template.read'
  | 'template.manage';

export type ProjectPermission =
  | 'project.read'
  | 'project.configure'
  | 'project.delete'
  | 'pipeline.manage'
  | 'build.trigger'
  | 'build.cancel'
  | 'build.approve';

export interface UserItem {
  id: string;
  username: string;
  display_name: string;
  email: string;
  is_admin: boolean;
  global_permissions: string[];
  is_active: boolean;
  last_login_at: string | null;
  created_at: string;
  updated_at: string;
}

export interface UserOption {
  id: string;
  username: string;
  display_name: string;
}

export interface CurrentUser {
  id: string | null;
  username: string;
  display_name: string;
  email: string;
  is_admin: boolean;
  global_permissions: string[];
  auth_enabled: boolean;
}

export interface ProjectPermissionEntry {
  user_id: string;
  username: string;
  display_name: string;
  is_admin: boolean;
  permissions: string[];
}

export interface ProjectPermissionsData {
  project_id: string;
  inherit_global_permissions: boolean;
  my_permissions: string[];
  entries: ProjectPermissionEntry[];
}

export interface Template {
  id: string;
  name: string;
  description: string;
  definition: PipelineDef;
  category: string;
  created_at: string;
}

export interface HelmChartTemplate {
  id: string;
  name: string;
  version: string;
  description: string;
  files: Record<string, string>;
  created_at: string;
  updated_at: string;
}

export interface AuditLogItem {
  id: string;
  action: string;
  resource: string;
  resource_id: string | null;
  username: string;
  client_ip?: string;
  detail?: Record<string, unknown>;
  created_at: string;
}

export interface DashboardStats {
  projects: number;
  pipelines: number;
  builds_today: number;
  running: number;
  waiting: number;
  success_rate_30d: number;
  recent_builds: RecentBuildItem[];
}

export interface RecentBuildItem {
  id: string;
  pipeline_id: string;
  project_id: string;
  number: number;
  status: BuildStatus;
  branch: string;
  triggered_by: string;
  started_at: string | null;
  finished_at: string | null;
  created_at: string;
  pipeline_name: string;
  project_name: string;
}

export interface PendingApproval {
  id: string;
  pipeline_id: string;
  project_id: string;
  number: number;
  branch: string;
  triggered_by: string;
  created_at: string;
  pipeline_name: string;
  project_name: string;
  step_name: string;
  prompt: string | null;
  approvers: string[] | null;
  waiting_since: string | null;
  timeout_secs?: number | null;
  approval_deadline?: string | null;
}

export interface ApiToken {
  id: string;
  name: string;
  token_prefix: string;
  scopes: string[];
  expires_at: string | null;
  last_used_at: string | null;
  revoked_at: string | null;
  created_at: string;
}

export interface CreateApiTokenRequest {
  name: string;
  scopes?: string[];
  expires_in_days?: number | null;
}

export interface CreateApiTokenResponse {
  token: string;
  item: ApiToken;
}

export interface BranchInfo {
  name: string;
  commit?: { sha: string; url: string };
}

export interface LogEvent {
  event: string;
  receivedAt?: number;
  data: {
    build_id: string;
    step_name?: string;
    step_order?: number;
    content?: string;
    success?: boolean;
  };
}
