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
  created_at: string;
  updated_at: string;
}

export interface Pipeline {
  id: string;
  project_id: string;
  name: string;
  definition: PipelineDef;
  version: number;
  created_at: string;
  updated_at: string;
}

export interface PipelineDef {
  name: string;
  description?: string;
  params?: ParamDef[];
  env?: Record<string, string>;
  /** 点名执行环境。留空则跟随 SunMao 自己的部署环境。 */
  environment?: string;
  steps: StepDef[];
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

// 所有 step 共有的可选字段
export interface StepCommon {
  when?: string;
  continue_on_error?: boolean;
  workspace?: boolean;
  parallel_group?: string;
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

export type StepDef =
  | ({ type: 'git_clone'; name: string; url: string; branch?: string; credential?: string } & StepCommon)
  | ({ type: 'kaniko_build'; name: string; dockerfile: string; context: string; destination: string; credential: string; resources?: ResourceDef; timeout_secs?: number } & StepCommon)
  | ({ type: 'deploy'; name: string; namespace: string; deployment: string; image_overrides: { container: string; image: string }[] } & StepCommon)
  | ({ type: 'health_check'; name: string; namespace?: string; deployment?: string; kubeconfig_credential?: string; http_url?: string; timeout_secs?: number; poll_interval_secs?: number } & StepCommon)
  | ({ type: 'notification'; name: string; url: string; payload?: string } & StepCommon)
  | ({ type: 'http_request'; name: string; url: string; method?: string; headers?: Record<string, string>; body?: string; expect_status?: number } & StepCommon)
  | ({ type: 'wait'; name: string; duration_secs: number } & StepCommon)
  | ({ type: 'shell'; name: string; script: string; image?: string; kubeconfig_credential?: string; resources?: ResourceDef; timeout_secs?: number } & StepCommon)
  | ({ type: 'manual_approval'; name: string; prompt?: string; approvers?: string[] } & StepCommon)
  | ({ type: 'ssh_deploy'; name: string; credential: string; user: string; hosts: string[] | string; strategy?: RollingStrategy; artifact: SshArtifact; hooks?: SshHooks; health_check?: SshHealthCheck; on_failure?: OnFailure; rollback?: RollbackDef } & StepCommon)
    // DSL: 模板渲染（取代 sed -i 变量替换）
    | ({ type: 'render_template'; name: string; template: string; output: string; vars?: Record<string, string> } & StepCommon)
    // DSL: 循环展开（for_each）
    | ({ type: 'for_each'; name: string; items: string; var?: string; steps: StepDef[] } & StepCommon)
    | ({ type: 'print'; name: string; message: string } & StepCommon)
    | ({ type: 'if'; name: string; condition: string; then_steps?: StepDef[]; else_steps?: StepDef[] } & StepCommon)
    | ({ type: 'while'; name: string; condition: string; steps?: StepDef[] } & StepCommon)
    | ({ type: 'container_deploy'; name: string; image: string; container_name?: string } & StepCommon)
    | ({
        type: 'helm_deploy';
        name: string;
        action?: 'upgrade' | 'rollback' | 'uninstall' | 'template';
        release: string;
        namespace: string;
        chart?: string;
        chart_template?: string;
        repo_url?: string;
        version?: string;
        helm_version?: string;
        helm_image?: string;
        values_files?: string[];
        values_inline?: string;
        set?: Record<string, string>;
        set_secrets?: Record<string, string>;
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
  metadata: Record<string, unknown>;
  started_at: string | null;
  finished_at: string | null;
}

export interface Credential {
  id: string;
  name: string;
  cred_type: string;
  account_url?: string | null;
  created_at: string;
}

export interface ExecutionEnvironment {
  id: string;
  name: string;
  kind: 'local_docker' | 'remote_docker';
  docker_host?: string | null;
  is_default: boolean;
  created_at: string;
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
