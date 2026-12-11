import client from './client';
import type { Project, PaginatedResponse } from '../types';

export async function getProjects(page = 1, pageSize = 20, search?: string): Promise<PaginatedResponse<Project>> {
  const { data } = await client.get('/projects', {
    params: { page, page_size: pageSize, search },
  });
  return data;
}

export async function getProject(id: string): Promise<Project> {
  const { data } = await client.get(`/projects/${id}`);
  return data;
}

export async function createProject(payload: {
  name: string;
  description?: string;
  repo_url: string;
  default_branch?: string;
  credential_id?: string | null;
  git_provider_id?: string | null;
  repo_full_name?: string | null;
  webhook_secret?: string;
}): Promise<Project> {
  const { data } = await client.post('/projects', payload);
  return data;
}

export async function updateProject(
  id: string,
  payload: Partial<{
    name: string;
    description: string;
    repo_url: string;
    default_branch: string;
    credential_id: string | null;
    clear_credential: boolean;
    git_provider_id: string | null;
    clear_git_provider: boolean;
    repo_full_name: string | null;
    webhook_secret: string;
    clear_webhook_secret: boolean;
  }>
): Promise<Project> {
  const { data } = await client.put(`/projects/${id}`, payload);
  return data;
}

export async function deleteProject(id: string): Promise<void> {
  await client.delete(`/projects/${id}`);
}
