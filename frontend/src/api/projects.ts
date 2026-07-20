import client from './client';
import type { Project } from '../types';

export async function getProjects(): Promise<Project[]> {
  const { data } = await client.get('/projects');
  return data.items ?? data;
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
  credential_id?: string;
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
  }>
): Promise<Project> {
  const { data } = await client.put(`/projects/${id}`, payload);
  return data;
}

export async function deleteProject(id: string): Promise<void> {
  await client.delete(`/projects/${id}`);
}
