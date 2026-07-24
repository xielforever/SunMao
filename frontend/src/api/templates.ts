import client from './client';
import type { Template } from '../types';

export async function getTemplates(): Promise<Template[]> {
  const { data } = await client.get('/templates');
  return data;
}

export async function createTemplate(payload: {
  name: string;
  description?: string;
  definition: Record<string, unknown>;
  category?: string;
}): Promise<Template> {
  const { data } = await client.post('/templates', payload);
  return data;
}

export async function deleteTemplate(id: string): Promise<void> {
  await client.delete(`/templates/${id}`);
}
