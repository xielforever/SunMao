import { useCallback, useMemo } from 'react';
import { useNavigate } from 'react-router-dom';

const TOKEN_KEY = 'sunmao_token';
const USER_KEY = 'sunmao_user';

export interface AuthState {
  token: string | null;
  username: string | null;
  isAuthenticated: boolean;
}

export function useAuth(): AuthState & { logout: () => void } {
  const navigate = useNavigate();

  const token = localStorage.getItem(TOKEN_KEY);
  const username = localStorage.getItem(USER_KEY);

  const logout = useCallback(() => {
    localStorage.removeItem(TOKEN_KEY);
    localStorage.removeItem(USER_KEY);
    navigate('/login', { replace: true });
  }, [navigate]);

  return useMemo(() => ({
    token,
    username,
    isAuthenticated: !!token,
    logout,
  }), [token, username, logout]);
}
