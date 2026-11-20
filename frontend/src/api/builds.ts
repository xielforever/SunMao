import client from './client';
import type { Build, BuildStep, PaginatedResponse } from '../types';

export interface BuildFilters {
  page?: number;
  page_size?: number;
  status?: string;
  branch?: string;
}

export async function getBuilds(pipelineId: string, filters: BuildFilters = {}): Promise<PaginatedResponse<Build>> {
  const { data } = await client.get(`/pipelines/${pipelineId}/builds`, {
    params: { page: filters.page ?? 1, page_size: filters.page_size ?? 20, status: filters.status, branch: filters.branch },
  });
  return data;
}

export async function getBuild(id: string): Promise<Build & { steps: BuildStep[] }> {
  const { data } = await client.get(`/builds/${id}`);
  return data;
}

export async function cancelBuild(id: string): Promise<void> {
  await client.post(`/builds/${id}/cancel`);
}

export async function retryBuild(id: string): Promise<Build & { steps: BuildStep[] }> {
  const { data } = await client.post(`/builds/${id}/retry`);
  return data;
}

export function getBuildLogsUrl(buildId: string): string {
  // EventSource 无法设置 Authorization 头，通过 query 参数携带 token（后端中间件支持回退）
  const token = localStorage.getItem('sunmao_token');
  const base = `/api/builds/${buildId}/logs`;
  return token ? `${base}?token=${encodeURIComponent(token)}` : base;
}

export async function approveBuild(id: string, comment?: string): Promise<void> {
  await client.post(`/builds/${id}/approve`, { comment });
}

export async function rejectBuild(id: string, comment?: string): Promise<void> {
  await client.post(`/builds/${id}/reject`, { comment });
}
