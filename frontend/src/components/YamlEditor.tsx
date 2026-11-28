import React from 'react';
import * as monaco from 'monaco-editor';
import Editor, { loader } from '@monaco-editor/react';
import editorWorker from 'monaco-editor/esm/vs/editor/editor.worker?worker';
import { palette, tokens } from '../theme';

const globalScope = self as typeof self & {
  MonacoEnvironment?: { getWorker: () => Worker };
};
if (!globalScope.MonacoEnvironment) {
  globalScope.MonacoEnvironment = {
    getWorker() {
      return new editorWorker();
    },
  };
}
loader.config({ monaco });

interface Props {
  value: string;
  onChange?: (value: string) => void;
  readOnly?: boolean;
  height?: string | number;
}

const YamlEditor: React.FC<Props> = ({ value, onChange, readOnly = false, height = 400 }) => {
  const containerHeight = typeof height === 'number' ? `${height}px` : height;

  // 统一玻璃容器：所有 Monaco 实例共享同一描边 / 圆角外观
  return (
    <div
      style={{
        height: containerHeight,
        minHeight: 360,
        flex: height === '100%' ? 1 : undefined,
        border: `1px solid ${palette.glassBorder}`,
        borderRadius: tokens.radius,
        overflow: 'hidden',
      }}
    >
      <Editor
        height="100%"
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
