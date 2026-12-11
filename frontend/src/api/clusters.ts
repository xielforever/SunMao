import client from './client';
import type {
  AssetReferencesResponse,
  ClusterAuthMode,
  ClusterCapabilities,
  ClusterKind,
  ClusterRegistryBindingInput,
  ClusterRole,
  ContainerCluster,
  EnvPipelineImagesResult,
  ImageProfile,
  PrepullImagesResult,
  RuntimeAdapter,
  TestContainerClusterResult,
  WorkspaceMode,
} from '../types';

export interface CreateClusterPayload {
  name: string;
  kind: ClusterKind;
  description?: string;
  docker_host?: string | null;
  auth_mode?: ClusterAuthMode;
  runtime_adapter?: RuntimeAdapter;
  credential_id?: string | null;
  ssh_host_id?: string | null;
  default_registry_id?: string | null;
  registries?: ClusterRegistryBindingInput[];
  roles?: ClusterRole[];
  env_tag?: string;
  labels?: Record<string, string>;
  allowed_namespaces?: string[];
  scope?: 'global' | 'project';
  project_id?: string | null;
  workspace_mode?: WorkspaceMode;
  workspace_config?: Record<string, unknown>;
  image_profile?: ImageProfile | null;
  k8s_namespace?: string | null;
  enabled?: boolean;
  is_default?: boolean;
}

export interface UpdateClusterPayload extends Partial<CreateClusterPayload> {
  clear_credential?: boolean;
  clear_ssh_host?: boolean;
  clear_default_registry?: boolean;
}

export async function getClusterCapabilities(): Promise<ClusterCapabilities> {
  const { data } = await client.get('/clusters/capabilities');
  return data;
}

export async function getClusters(params?: {
  kind?: ClusterKind;
  role?: ClusterRole;
  env_tag?: string;
  scope?: 'global' | 'project';
  project_id?: string;
  q?: string;
}): Promise<ContainerCluster[]> {
  const { data } = await client.get('/clusters', { params });
  return data;
}

export async function getCluster(id: string): Promise<ContainerCluster> {
  const { data } = await client.get(`/clusters/${id}`);
  return data;
}

export async function createCluster(payload: CreateClusterPayload): Promise<ContainerCluster> {
  const { data } = await client.post('/clusters', payload);
  return data;
}

export async function updateCluster(
  id: string,
  payload: UpdateClusterPayload
): Promise<ContainerCluster> {
  const { data } = await client.put(`/clusters/${id}`, payload);
  return data;
}

export async function testCluster(id: string): Promise<TestContainerClusterResult> {
  const { data } = await client.post(`/clusters/${id}/test`);
  return data;
}

export async function testDraftCluster(payload: {
  kind: ClusterKind;
  docker_host?: string | null;
  auth_mode?: ClusterAuthMode;
  runtime_adapter?: RuntimeAdapter;
  credential_id?: string | null;
  ssh_host_id?: string | null;
  default_registry_id?: string | null;
  registries?: ClusterRegistryBindingInput[];
  allowed_namespaces?: string[];
  workspace_mode?: WorkspaceMode;
  workspace_config?: Record<string, unknown>;
  image_profile?: ImageProfile | null;
  k8s_namespace?: string | null;
}): Promise<TestContainerClusterResult> {
  const { data } = await client.post('/clusters/test-draft', payload);
  return data;
}

export async function prepullClusterImages(
  id: string,
  images?: string[]
): Promise<PrepullImagesResult> {
  const { data } = await client.post(`/clusters/${id}/prepull`, { images });
  return data;
}

export async function getClusterPipelineImages(id: string): Promise<EnvPipelineImagesResult> {
  const { data } = await client.get(`/clusters/${id}/pipeline-images`);
  return data;
}

export async function getClusterReferences(id: string): Promise<AssetReferencesResponse> {
  const { data } = await client.get(`/clusters/${id}/references`);
  return data;
}

export async function deleteCluster(id: string, force = false): Promise<void> {
  await client.delete(`/clusters/${id}`, {
    params: force ? { force: true } : undefined,
  });
}
