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
  env?: Record<string, string>;
  steps: StepDef[];
}

export type StepDef =
  | { type: 'git_clone'; name: string; url: string; branch?: string; credential?: string; parallel_group?: string }
  | { type: 'kaniko_build'; name: string; dockerfile: string; context: string; destination: string; credential: string; resources?: { cpu: string; memory: string }; timeout_secs?: number; parallel_group?: string }
  | { type: 'deploy'; name: string; namespace: string; deployment: string; image_overrides: { container: string; image: string }[]; parallel_group?: string }
  | { type: 'health_check'; name: string; namespace: string; deployment: string; http_url?: string; timeout_secs?: number; poll_interval_secs?: number; parallel_group?: string };

export type BuildStatus = 'pending' | 'running' | 'success' | 'failed' | 'cancelled';

export interface Build {
  id: string;
  pipeline_id: string;
  number: number;
  status: BuildStatus;
  branch: string;
  commit_sha: string | null;
  commit_msg: string | null;
  triggered_by: string;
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
  created_at: string;
}

export interface LogEvent {
  event: string;
  data: {
    build_id: string;
    step_name?: string;
    step_order?: number;
    content?: string;
    success?: boolean;
  };
}
