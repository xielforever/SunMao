import api from './client';
import type { HelmChartTemplate } from '../types';

export const getHelmCharts = () =>
  api.get<HelmChartTemplate[]>('/helm-charts').then((r) => r.data);

export const getHelmChart = (id: string) =>
  api.get<HelmChartTemplate>(`/helm-charts/${id}`).then((r) => r.data);

export const createHelmChart = (data: {
  name: string;
  version?: string;
  description?: string;
  files: Record<string, string>;
}) => api.post<HelmChartTemplate>('/helm-charts', data).then((r) => r.data);

export const updateHelmChart = (
  id: string,
  data: {
    version?: string;
    description?: string;
    files?: Record<string, string>;
  },
) => api.put<HelmChartTemplate>(`/helm-charts/${id}`, data).then((r) => r.data);

export const deleteHelmChart = (id: string) =>
  api.delete(`/helm-charts/${id}`);
