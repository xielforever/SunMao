import client from './client';
import type {
  EnvPipelineImagesResult,
  EnvRegistryBindingInput,
  ExecutionCapabilities,
  ExecutionEnvAuthMode,
  ExecutionEnvKind,
  ExecutionEnvironment,
  ImageProfile,
  PrepullImagesResult,
  RuntimeAdapter,
  TestExecutionEnvResult,
} from '../types';

export interface ExecutionEnvPayload {
  name: string;
  kind: ExecutionEnvKind;
  description?: string;
  docker_host?: string | null;
  auth_mode?: ExecutionEnvAuthMode;
  runtime_adapter?: RuntimeAdapter;
  credential_id?: string | null;
  default_registry_credential_id?: string | null;
  clear_default_registry?: boolean;
  registries?: EnvRegistryBindingInput[];
  image_profile?: ImageProfile | Record<string, unknown>;
  k8s_namespace?: string | null;
  enabled?: boolean;
  is_default?: boolean;
}

export async function getExecutionCapabilities(): Promise<ExecutionCapabilities> {
  const { data } = await client.get('/execution-environments/capabilities');
  return data;
}

export async function getExecutionEnvironments(): Promise<ExecutionEnvironment[]> {
  const { data } = await client.get('/execution-environments');
  return data;
}

export async function createExecutionEnvironment(
  payload: ExecutionEnvPayload
): Promise<ExecutionEnvironment> {
  const { data } = await client.post('/execution-environments', payload);
  return data;
}

export async function updateExecutionEnvironment(
  id: string,
  payload: Partial<ExecutionEnvPayload>
): Promise<ExecutionEnvironment> {
  const { data } = await client.put(`/execution-environments/${id}`, payload);
  return data;
}

export async function testExecutionEnvironment(id: string): Promise<TestExecutionEnvResult> {
  const { data } = await client.post(`/execution-environments/${id}/test`);
  return data;
}

export async function testDraftExecutionEnvironment(payload: {
  kind: ExecutionEnvKind;
  docker_host?: string | null;
  auth_mode?: ExecutionEnvAuthMode;
  runtime_adapter?: RuntimeAdapter;
  credential_id?: string | null;
  default_registry_credential_id?: string | null;
  registries?: EnvRegistryBindingInput[];
  image_profile?: ImageProfile | Record<string, unknown>;
  k8s_namespace?: string | null;
}): Promise<TestExecutionEnvResult> {
  const { data } = await client.post('/execution-environments/test', payload);
  return data;
}

export async function prepullExecutionEnvironmentImages(
  id: string,
  images: string[] = []
): Promise<PrepullImagesResult> {
  const { data } = await client.post(`/execution-environments/${id}/prepull`, { images });
  return data;
}

export async function getExecutionEnvironmentPipelineImages(
  id: string
): Promise<EnvPipelineImagesResult> {
  const { data } = await client.get(`/execution-environments/${id}/pipeline-images`);
  return data;
}

export async function deleteExecutionEnvironment(id: string, force = false): Promise<void> {
  await client.delete(`/execution-environments/${id}`, {
    params: force ? { force: true } : undefined,
  });
}
