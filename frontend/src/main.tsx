import React from 'react';
import ReactDOM from 'react-dom/client';
import dayjs from 'dayjs';
import relativeTime from 'dayjs/plugin/relativeTime';
import 'dayjs/locale/zh-cn';
import App from './App';

dayjs.extend(relativeTime);
dayjs.locale('zh-cn');
// Web 字体（自托管，不依赖外部 CDN）—— 后期接 CDN 见 styles/fonts.css
// Inter：拉丁/数字（可变字重，神似 SF Pro）—— 正文/UI
import '@fontsource-variable/inter';
// Manrope：温润几何无衬线（可变）—— 标题/展示
import '@fontsource-variable/manrope';
// Sora：几何无衬线（可变）—— 品牌字标 SunMao
import '@fontsource-variable/sora';
// JetBrains Mono：等宽（可变）—— 编号/SHA/时长/日志
import '@fontsource-variable/jetbrains-mono';
// Noto Sans SC：仅加载简体中文子集（400 正文 / 500 中标题 / 600 半粗 / 700 粗体），控制体积
// 中文标题需真粗体：sm-page-title / sm-heading 的 font-weight:700 与 Card 标题的 600
// 在中文回退到 Noto 时必须有对应字重文件，否则浏览器会合成伪粗体
import '@fontsource/noto-sans-sc/chinese-simplified-400.css';
import '@fontsource/noto-sans-sc/chinese-simplified-500.css';
import '@fontsource/noto-sans-sc/chinese-simplified-600.css';
import '@fontsource/noto-sans-sc/chinese-simplified-700.css';
// 字体加载层（CDN 接入的单一配置入口）
import './styles/fonts.css';
import './styles/global.css';

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
);
