import client from './client';
import type {
  AssetReferencesResponse,
  BranchInfo,
  GitProvider,
  GitProviderType,
  GitRepoSummary,
  TestGitProviderResult,
} from '../types';

export async function getGitProviders(params?: {
  provider?: GitProviderType;
  q?: string;
}): Promise<GitProvider[]> {
  const { data } = await client.get('/git-providers', { params });
  return data;
}

export async function getGitProvider(id: string): Promise<GitProvider> {
  const { data } = await client.get(`/git-providers/${id}`);
  return data;
}

export async function createGitProvider(payload: {
  name: string;
  provider: GitProviderType;
  base_url: string;
  api_base_url?: string;
  credential_id?: string | null;
  webhook_secret?: string;
  tls_verify?: boolean;
  ca_cert?: string | null;
  description?: string;
}): Promise<GitProvider> {
  const { data } = await client.post('/git-providers', payload);
  return data;
}

export async function updateGitProvider(
  id: string,
  payload: Partial<{
    name: string;
    provider: GitProviderType;
    base_url: string;
    api_base_url: string;
    credential_id: string | null;
    clear_credential: boolean;
    webhook_secret: string;
    clear_webhook_secret: boolean;
    tls_verify: boolean;
    ca_cert: string | null;
    clear_ca_cert: boolean;
    description: string;
  }>
): Promise<GitProvider> {
  const { data } = await client.put(`/git-providers/${id}`, payload);
  return data;
}

export async function deleteGitProvider(id: string): Promise<void> {
  await client.delete(`/git-providers/${id}`);
}

export async function testDraftGitProvider(payload: {
  provider: GitProviderType;
  base_url: string;
  api_base_url?: string;
  credential_id?: string | null;
  tls_verify?: boolean;
  ca_cert?: string | null;
}): Promise<TestGitProviderResult> {
  const { data } = await client.post('/git-providers/test-draft', payload);
  return data;
}

export async function testGitProvider(id: string): Promise<TestGitProviderResult> {
  const { data } = await client.post(`/git-providers/${id}/test`);
  return data;
}

export async function getGitProviderRepos(id: string, q?: string): Promise<GitRepoSummary[]> {
  const { data } = await client.get(`/git-providers/${id}/repos`, { params: q ? { q } : undefined });
  return data;
}

export async function getGitProviderBranches(id: string, repo: string): Promise<BranchInfo[]> {
  const { data } = await client.get(`/git-providers/${id}/branches`, { params: { repo } });
  return data;
}

export async function getGitProviderReferences(id: string): Promise<AssetReferencesResponse> {
  const { data } = await client.get(`/git-providers/${id}/references`);
  return data;
}
