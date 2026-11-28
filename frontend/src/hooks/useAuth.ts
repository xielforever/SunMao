import { useCallback } from 'react';
import { useNavigate } from 'react-router-dom';
import { useAuthContext } from '../contexts/AuthContext';

export function useAuth() {
  const navigate = useNavigate();
  const ctx = useAuthContext();

  const logout = useCallback(() => {
    ctx.clearSession();
    navigate('/login', { replace: true });
  }, [ctx, navigate]);

  return {
    ...ctx,
    logout,
  };
}
