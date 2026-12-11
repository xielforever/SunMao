import client from './client';
import type {
  ArtifactRegistry,
  ArtifactRegistryKind,
  AssetReferencesResponse,
  HelmRepoChartSummary,
  InlineRegistryCredentialInput,
  TestArtifactRegistryResult,
} from '../types';

export async function getRegistries(params?: {
  kind?: ArtifactRegistryKind;
  scope?: 'global' | 'project';
  project_id?: string;
  q?: string;
}): Promise<ArtifactRegistry[]> {
  const { data } = await client.get('/registries', { params });
  return data;
}

export async function getRegistry(id: string): Promise<ArtifactRegistry> {
  const { data } = await client.get(`/registries/${id}`);
  return data;
}

export async function createRegistry(payload: {
  name: string;
  kind: ArtifactRegistryKind;
  endpoint: string;
  default_namespace?: string;
  credential_id?: string | null;
  inline_credential?: InlineRegistryCredentialInput;
  tls_verify?: boolean;
  ca_cert?: string | null;
  is_mirror_proxy?: boolean;
  mirror_for?: string[];
  scope?: 'global' | 'project';
  project_id?: string | null;
  description?: string;
}): Promise<ArtifactRegistry> {
  const { data } = await client.post('/registries', payload);
  return data;
}

export async function updateRegistry(
  id: string,
  payload: Partial<{
    name: string;
    kind: ArtifactRegistryKind;
    endpoint: string;
    default_namespace: string;
    credential_id: string | null;
    clear_credential: boolean;
    inline_credential: InlineRegistryCredentialInput;
    tls_verify: boolean;
    ca_cert: string | null;
    clear_ca_cert: boolean;
    is_mirror_proxy: boolean;
    mirror_for: string[];
    scope: 'global' | 'project';
    project_id: string | null;
    description: string;
  }>
): Promise<ArtifactRegistry> {
  const { data } = await client.put(`/registries/${id}`, payload);
  return data;
}

export async function deleteRegistry(id: string): Promise<void> {
  await client.delete(`/registries/${id}`);
}

export async function testDraftRegistry(payload: {
  kind: ArtifactRegistryKind;
  endpoint: string;
  default_namespace?: string;
  credential_id?: string | null;
  inline_credential?: InlineRegistryCredentialInput;
  tls_verify?: boolean;
  ca_cert?: string | null;
}): Promise<TestArtifactRegistryResult> {
  const { data } = await client.post('/registries/test-draft', payload);
  return data;
}

export async function testRegistry(id: string): Promise<TestArtifactRegistryResult> {
  const { data } = await client.post(`/registries/${id}/test`);
  return data;
}

export async function getRegistryReferences(id: string): Promise<AssetReferencesResponse> {
  const { data } = await client.get(`/registries/${id}/references`);
  return data;
}

export async function getRegistryCharts(id: string): Promise<HelmRepoChartSummary[]> {
  const { data } = await client.get(`/registries/${id}/charts`);
  return data;
}
