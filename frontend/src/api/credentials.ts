import client from './client';
import type {
  Credential,
  CredentialReferences,
  GenerateSshKeyResponse,
  PaginatedResponse,
  TestCredentialResult,
} from '../types';

export async function getCredentials(
  page = 1,
  pageSize = 20,
  filters?: {
    scope?: 'global' | 'project';
    project_id?: string;
    category?: string;
    capability?: string;
    cred_type?: string;
    q?: string;
  }
): Promise<PaginatedResponse<Credential>> {
  const { data } = await client.get('/credentials', {
    params: { page, page_size: pageSize, ...filters },
  });
  return data;
}

export async function createCredential(payload: {
  name: string;
  cred_type: string;
  description?: string;
  data: Record<string, unknown>;
  secret_keys?: string[];
  scope?: 'global' | 'project';
  project_id?: string;
  expires_at?: string | null;
}): Promise<Credential> {
  const { data } = await client.post('/credentials', payload);
  return data;
}

export async function updateCredential(
  id: string,
  payload: {
    description?: string;
    data?: Record<string, unknown>;
    secret_keys?: string[];
    scope?: 'global' | 'project';
    project_id?: string | null;
    expires_at?: string | null;
    clear_expires_at?: boolean;
  }
): Promise<Credential> {
  const { data } = await client.put(`/credentials/${id}`, payload);
  return data;
}

export async function generateSshKeyCredential(payload: {
  name: string;
  scope?: 'global' | 'project';
  project_id?: string;
  comment?: string;
}): Promise<GenerateSshKeyResponse> {
  const { data } = await client.post('/credentials/generate-ssh-key', payload);
  return data;
}

export async function updateCredentialScope(
  id: string,
  payload: { scope: 'global' | 'project'; project_id?: string | null }
): Promise<Credential> {
  const { data } = await client.put(`/credentials/${id}/scope`, payload);
  return data;
}

export async function getCredentialReferences(id: string): Promise<CredentialReferences> {
  const { data } = await client.get(`/credentials/${id}/references`);
  return data;
}

export async function testCredential(
  id: string,
  payload?: { repo_url?: string }
): Promise<TestCredentialResult> {
  const { data } = await client.post(`/credentials/${id}/test`, payload ?? {});
  return data;
}

export async function testDraftCredential(payload: {
  cred_type: string;
  data: Record<string, unknown>;
  repo_url?: string;
}): Promise<TestCredentialResult> {
  const { data } = await client.post('/credentials/test-draft', payload);
  return data;
}

export async function deleteCredential(id: string): Promise<void> {
  await client.delete(`/credentials/${id}`);
}
