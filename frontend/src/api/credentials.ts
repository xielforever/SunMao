import client from './client';
import type {
  Credential,
  GenerateSshKeyResponse,
  PaginatedResponse,
  TestRegistryResult,
} from '../types';

export async function getCredentials(
  page = 1,
  pageSize = 20,
  filters?: { scope?: 'global' | 'project'; project_id?: string }
): Promise<PaginatedResponse<Credential>> {
  const { data } = await client.get('/credentials', {
    params: { page, page_size: pageSize, ...filters },
  });
  return data;
}

export async function createCredential(payload: {
  name: string;
  cred_type: string;
  data: Record<string, unknown>;
  scope?: 'global' | 'project';
  project_id?: string;
}): Promise<Credential> {
  const { data } = await client.post('/credentials', payload);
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

export async function testCredential(id: string): Promise<TestRegistryResult> {
  const { data } = await client.post(`/credentials/${id}/test`);
  return data;
}

export async function deleteCredential(id: string): Promise<void> {
  await client.delete(`/credentials/${id}`);
}
