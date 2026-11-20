import client from './client';
import type { AuditLogItem, PaginatedResponse } from '../types';

export interface AuditLogFilters {
  page?: number;
  page_size?: number;
  username?: string;
  action?: string;
  resource?: string;
}

export async function getAuditLogs(filters: AuditLogFilters = {}): Promise<PaginatedResponse<AuditLogItem>> {
  const { data } = await client.get('/audit-logs', { params: filters });
  return data;
}
