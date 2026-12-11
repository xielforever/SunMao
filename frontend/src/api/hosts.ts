import client from './client';
import type {
  AssetReferencesResponse,
  ClusterRole,
  ContainerCluster,
  RuntimeAdapter,
  SshHost,
  SshHostGroup,
  TestSshHostGroupResult,
  TestSshHostResult,
} from '../types';

export async function getHosts(params?: {
  env_tag?: string;
  scope?: 'global' | 'project';
  project_id?: string;
  q?: string;
}): Promise<SshHost[]> {
  const { data } = await client.get('/hosts', { params });
  return data;
}

export async function getHost(id: string): Promise<SshHost> {
  const { data } = await client.get(`/hosts/${id}`);
  return data;
}

export async function createHost(payload: {
  name: string;
  address: string;
  port?: number;
  username?: string;
  credential_id: string;
  env_tag?: string;
  labels?: Record<string, string>;
  scope?: 'global' | 'project';
  project_id?: string | null;
  description?: string;
}): Promise<SshHost> {
  const { data } = await client.post('/hosts', payload);
  return data;
}

export async function updateHost(
  id: string,
  payload: Partial<{
    name: string;
    address: string;
    port: number;
    username: string;
    credential_id: string;
    env_tag: string;
    labels: Record<string, string>;
    scope: 'global' | 'project';
    project_id: string | null;
    description: string;
  }>
): Promise<SshHost> {
  const { data } = await client.put(`/hosts/${id}`, payload);
  return data;
}

export async function deleteHost(id: string): Promise<void> {
  await client.delete(`/hosts/${id}`);
}

export async function testDraftHost(payload: {
  address: string;
  port?: number;
  username?: string;
  credential_id: string;
}): Promise<TestSshHostResult> {
  const { data } = await client.post('/hosts/test-draft', payload);
  return data;
}

export async function testHost(id: string): Promise<TestSshHostResult> {
  const { data } = await client.post(`/hosts/${id}/test`);
  return data;
}

export async function promoteHostToDockerCluster(
  id: string,
  payload?: {
    cluster_name?: string;
    roles?: ClusterRole[];
    runtime_adapter?: RuntimeAdapter;
  }
): Promise<ContainerCluster> {
  const { data } = await client.post(`/hosts/${id}/promote-docker-cluster`, payload || {});
  return data;
}

export async function getHostReferences(id: string): Promise<AssetReferencesResponse> {
  const { data } = await client.get(`/hosts/${id}/references`);
  return data;
}

export async function getHostGroups(params?: {
  env_tag?: string;
  scope?: 'global' | 'project';
  project_id?: string;
  q?: string;
}): Promise<SshHostGroup[]> {
  const { data } = await client.get('/host-groups', { params });
  return data;
}

export async function getHostGroup(id: string): Promise<SshHostGroup> {
  const { data } = await client.get(`/host-groups/${id}`);
  return data;
}

export async function createHostGroup(payload: {
  name: string;
  env_tag?: string;
  description?: string;
  scope?: 'global' | 'project';
  project_id?: string | null;
  members: { host_id: string; sort_order?: number }[];
}): Promise<SshHostGroup> {
  const { data } = await client.post('/host-groups', payload);
  return data;
}

export async function updateHostGroup(
  id: string,
  payload: Partial<{
    name: string;
    env_tag: string;
    description: string;
    scope: 'global' | 'project';
    project_id: string | null;
    members: { host_id: string; sort_order?: number }[];
  }>
): Promise<SshHostGroup> {
  const { data } = await client.put(`/host-groups/${id}`, payload);
  return data;
}

export async function deleteHostGroup(id: string): Promise<void> {
  await client.delete(`/host-groups/${id}`);
}

export async function testHostGroup(id: string): Promise<TestSshHostGroupResult> {
  const { data } = await client.post(`/host-groups/${id}/test`);
  return data;
}

export async function getHostGroupReferences(id: string): Promise<AssetReferencesResponse> {
  const { data } = await client.get(`/host-groups/${id}/references`);
  return data;
}
