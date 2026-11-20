import axios from 'axios';

const client = axios.create({
  baseURL: '/api',
  timeout: 30000,
  headers: {
    'Content-Type': 'application/json',
  },
});

// 请求拦截器：注入 JWT token
client.interceptors.request.use((config) => {
  const token = localStorage.getItem('sunmao_token');
  if (token) {
    config.headers.Authorization = `Bearer ${token}`;
  }
  return config;
});

client.interceptors.response.use(
  (res) => res,
  (err) => {
    // 401 时跳转登录页
    if (err.response?.status === 401) {
      localStorage.removeItem('sunmao_token');
      localStorage.removeItem('sunmao_user');
      if (window.location.pathname !== '/login') {
        window.location.href = '/login';
      }
    }
    const errorData = err.response?.data?.error;
    const msg =
      typeof errorData === 'string'
        ? errorData
        : errorData?.message || err.message || '请求失败';
    return Promise.reject(new Error(msg));
  }
);

export default client;
