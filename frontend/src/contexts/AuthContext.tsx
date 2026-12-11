import React, { createContext, useCallback, useContext, useMemo, useState } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { getMe } from '../api/users';
import type { CurrentUser } from '../types';

const TOKEN_KEY = 'sunmao_token';
const USER_KEY = 'sunmao_user';

const ALL_GLOBAL_PERMS = [
  'overall.read',
  'user.manage',
  'audit.read',
  'project.create',
  'project.read_all',
  'project.manage_all',
  'credential.read',
  'credential.manage',
  'toolchain.read',
  'toolchain.manage',
  'registry.read',
  'registry.manage',
  'git_provider.read',
  'git_provider.manage',
  'cluster.read',
  'cluster.manage',
  'host.read',
  'host.manage',
  'template.read',
  'template.manage',
];

export interface AuthContextValue {
  token: string | null;
  username: string | null;
  displayName: string;
  isAuthenticated: boolean;
  isAuthLoading: boolean;
  isAdmin: boolean;
  globalPermissions: string[];
  currentUser: CurrentUser | null;
  hasGlobalPerm: (perm: string) => boolean;
  setSession: (token: string, username: string) => void;
  clearSession: () => void;
  refreshMe: () => Promise<void>;
}

const AuthContext = createContext<AuthContextValue | null>(null);

export const AuthProvider: React.FC<{ children: React.ReactNode }> = ({ children }) => {
  const queryClient = useQueryClient();
  const [token, setToken] = useState<string | null>(() => localStorage.getItem(TOKEN_KEY));
  const [storedUsername, setStoredUsername] = useState<string | null>(() => localStorage.getItem(USER_KEY));

  const { data: me, isError, isLoading } = useQuery({
    queryKey: ['auth-me', token],
    queryFn: getMe,
    enabled: !!token,
    retry: false,
    staleTime: 30_000,
  });

  const setSession = useCallback(
    (nextToken: string, nextUsername: string) => {
      localStorage.setItem(TOKEN_KEY, nextToken);
      localStorage.setItem(USER_KEY, nextUsername);
      setToken(nextToken);
      setStoredUsername(nextUsername);
      queryClient.invalidateQueries({ queryKey: ['auth-me'] });
    },
    [queryClient]
  );

  const clearSession = useCallback(() => {
    localStorage.removeItem(TOKEN_KEY);
    localStorage.removeItem(USER_KEY);
    setToken(null);
    setStoredUsername(null);
    queryClient.clear();
  }, [queryClient]);

  const refreshMe = useCallback(async () => {
    await queryClient.invalidateQueries({ queryKey: ['auth-me'] });
  }, [queryClient]);

  // 兼容旧版后端（未实现 /api/auth/me 时优雅降级为管理员视角避免白屏）
  const fallbackUser: CurrentUser | null = token && isError
    ? {
        id: null,
        username: storedUsername || 'admin',
        display_name: storedUsername || 'admin',
        email: '',
        is_admin: true,
        global_permissions: ALL_GLOBAL_PERMS,
        auth_enabled: true,
      }
    : null;

  const effectiveUser = me ?? fallbackUser;
  const isAdmin = effectiveUser?.is_admin ?? true;
  const globalPermissions = effectiveUser?.global_permissions ?? ALL_GLOBAL_PERMS;

  const hasGlobalPerm = useCallback(
    (perm: string) => {
      if (isAdmin || perm === 'overall.read') return true;
      if (globalPermissions.includes(perm)) return true;
      if (perm === 'project.read_all' && globalPermissions.includes('project.manage_all')) return true;
      if (perm === 'credential.read' && globalPermissions.includes('credential.manage')) return true;
      if (perm === 'toolchain.read' && globalPermissions.includes('toolchain.manage')) return true;
      if (perm === 'registry.read' && globalPermissions.includes('registry.manage')) return true;
      if (perm === 'git_provider.read' && globalPermissions.includes('git_provider.manage')) return true;
      if (perm === 'cluster.read' && globalPermissions.includes('cluster.manage')) return true;
      if (perm === 'host.read' && globalPermissions.includes('host.manage')) return true;
      if (perm === 'template.read' && globalPermissions.includes('template.manage')) return true;
      return false;
    },
    [isAdmin, globalPermissions]
  );

  const value = useMemo<AuthContextValue>(
    () => ({
      token,
      username: effectiveUser?.username ?? storedUsername,
      displayName: effectiveUser?.display_name || effectiveUser?.username || storedUsername || '',
      isAuthenticated: !!token,
      isAuthLoading: !!token && isLoading,
      isAdmin,
      globalPermissions,
      currentUser: effectiveUser,
      hasGlobalPerm,
      setSession,
      clearSession,
      refreshMe,
    }),
    [token, effectiveUser, storedUsername, isAdmin, globalPermissions, hasGlobalPerm, setSession, clearSession, refreshMe]
  );

  return <AuthContext.Provider value={value}>{children}</AuthContext.Provider>;
};

export function useAuthContext(): AuthContextValue {
  const ctx = useContext(AuthContext);
  if (!ctx) {
    throw new Error('useAuthContext must be used inside AuthProvider');
  }
  return ctx;
}
