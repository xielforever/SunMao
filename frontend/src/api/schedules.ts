import client from './client';
import type { PipelineSchedule } from '../types';

export async function getProjectSchedules(projectId: string): Promise<PipelineSchedule[]> {
  const { data } = await client.get(`/projects/${projectId}/schedules`);
  return data;
}

export async function createSchedule(
  pipelineId: string,
  payload: {
    name: string;
    cron_expr: string;
    timezone?: string;
    branch?: string;
    params?: Record<string, string>;
    enabled?: boolean;
  }
): Promise<PipelineSchedule> {
  const { data } = await client.post(`/pipelines/${pipelineId}/schedules`, payload);
  return data;
}

export async function updateSchedule(
  id: string,
  payload: {
    name?: string;
    cron_expr?: string;
    timezone?: string;
    branch?: string;
    params?: Record<string, string>;
    enabled?: boolean;
  }
): Promise<PipelineSchedule> {
  const { data } = await client.put(`/schedules/${id}`, payload);
  return data;
}

export async function deleteSchedule(id: string): Promise<void> {
  await client.delete(`/schedules/${id}`);
}

export async function triggerSchedule(id: string): Promise<{ build_id: string; number: number }> {
  const { data } = await client.post(`/schedules/${id}/trigger`);
  return data;
}
