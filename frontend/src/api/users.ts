import client from './client';
import type {
  CurrentUser,
  ProjectPermissionsData,
  UserItem,
  UserOption,
} from '../types';

export interface LoginResponse {
  token: string;
  expires_in: number;
  username: string;
  display_name?: string;
  is_admin?: boolean;
  global_permissions?: string[];
}

export async function getMe(): Promise<CurrentUser> {
  const { data } = await client.get('/auth/me');
  return data;
}

export async function changePassword(payload: {
  old_password: string;
  new_password: string;
}): Promise<LoginResponse> {
  const { data } = await client.post('/auth/change-password', payload);
  return data;
}

export async function getUsers(search?: string): Promise<UserItem[]> {
  const { data } = await client.get('/users', {
    params: search ? { search } : undefined,
  });
  return data;
}

export async function getUserOptions(): Promise<UserOption[]> {
  const { data } = await client.get('/users/options');
  return data;
}

export async function createUser(payload: {
  username: string;
  display_name?: string;
  email?: string;
  password: string;
  is_admin: boolean;
  global_permissions: string[];
  is_active?: boolean;
}): Promise<UserItem> {
  const { data } = await client.post('/users', payload);
  return data;
}

export async function updateUser(
  id: string,
  payload: {
    display_name?: string;
    email?: string;
    is_admin?: boolean;
    global_permissions?: string[];
    is_active?: boolean;
  }
): Promise<UserItem> {
  const { data } = await client.put(`/users/${id}`, payload);
  return data;
}

export async function resetUserPassword(id: string, new_password: string): Promise<void> {
  await client.post(`/users/${id}/reset-password`, { new_password });
}

export async function deleteUser(id: string): Promise<void> {
  await client.delete(`/users/${id}`);
}

export async function getProjectPermissions(projectId: string): Promise<ProjectPermissionsData> {
  const { data } = await client.get(`/projects/${projectId}/permissions`);
  return data;
}

export async function updateProjectPermissions(
  projectId: string,
  payload: {
    inherit_global_permissions: boolean;
    entries: { user_id: string; permissions: string[] }[];
  }
): Promise<ProjectPermissionsData> {
  const { data } = await client.put(`/projects/${projectId}/permissions`, payload);
  return data;
}
