import React from 'react';
import Editor from '@monaco-editor/react';
import { palette, tokens } from '../theme';

interface Props {
  value: string;
  onChange?: (value: string) => void;
  readOnly?: boolean;
  height?: string | number;
}

const YamlEditor: React.FC<Props> = ({ value, onChange, readOnly = false, height = 400 }) => {
  // 统一玻璃容器：所有 Monaco 实例共享同一描边 / 圆角外观
  return (
    <div style={{ border: `1px solid ${palette.glassBorder}`, borderRadius: tokens.radius, overflow: 'hidden' }}>
      <Editor
        height={height}
        language="yaml"
        theme="vs-dark"
        value={value}
        onChange={(v) => onChange?.(v || '')}
        options={{
          readOnly,
          minimap: { enabled: false },
          fontSize: 13,
          lineNumbers: 'on',
          scrollBeyondLastLine: false,
          automaticLayout: true,
          tabSize: 2,
          wordWrap: 'on',
        }}
      />
    </div>
  );
};

export default YamlEditor;
