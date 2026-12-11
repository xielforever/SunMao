import client from './client';
import type { CredentialFieldDef, CredentialType } from '../types';

export async function getCredentialTypes(filters?: {
  category?: string;
  capability?: string;
}): Promise<CredentialType[]> {
  const { data } = await client.get('/credential-types', { params: filters });
  return data;
}

export async function createCredentialType(payload: {
  type_key: string;
  label: string;
  category?: string;
  tone?: string;
  description?: string;
  fields: CredentialFieldDef[];
  injection_defaults?: Record<string, unknown>;
}): Promise<CredentialType> {
  const { data } = await client.post('/credential-types', payload);
  return data;
}

export async function updateCredentialType(
  typeKey: string,
  payload: {
    label?: string;
    tone?: string;
    description?: string;
    fields?: CredentialFieldDef[];
    injection_defaults?: Record<string, unknown>;
  }
): Promise<CredentialType> {
  const { data } = await client.put(`/credential-types/${encodeURIComponent(typeKey)}`, payload);
  return data;
}

export async function deleteCredentialType(typeKey: string): Promise<void> {
  await client.delete(`/credential-types/${encodeURIComponent(typeKey)}`);
}
