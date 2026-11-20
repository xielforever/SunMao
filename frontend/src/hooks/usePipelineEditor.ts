import { useState, useCallback, useMemo } from 'react';
import * as yaml from 'js-yaml';
import type { PipelineDef, StepDef, ParamDef } from '../types';

/** Pipeline 编辑器数据模型 Hook */
export function usePipelineEditor(initialYaml?: string) {
  const [pipelineDef, setPipelineDef] = useState<PipelineDef | null>(() => {
    if (!initialYaml) return null;
    return parseYaml(initialYaml);
  });
  const [parseError, setParseError] = useState<string | null>(null);

  /** 从 YAML 解析 PipelineDef */
  function parseYaml(text: string): PipelineDef | null {
    try {
      const obj = yaml.load(text) as any;
      if (!obj || typeof obj !== 'object') {
        setParseError('YAML 内容为空或格式错误');
        return null;
      }
      setParseError(null);
      return obj as PipelineDef;
    } catch (e: any) {
      setParseError(`YAML 解析错误: ${e.message}`);
      return null;
    }
  }

  /** 从 YAML 字符串同步（用户编辑 YAML Tab 后调用） */
  const syncFromYaml = useCallback((text: string) => {
    const def = parseYaml(text);
    if (def) {
      setPipelineDef(def);
    }
  }, []);

  /** 序列化为 YAML 字符串 */
  const toYaml = useCallback((): string => {
    if (!pipelineDef) return '';
    return yaml.dump(pipelineDef, { lineWidth: 120, noRefs: true, sortKeys: false });
  }, [pipelineDef]);

  /** 更新顶层字段 */
  const updateMeta = useCallback(<K extends keyof PipelineDef>(key: K, value: PipelineDef[K]) => {
    setPipelineDef(prev => {
      if (!prev) return prev;
      return { ...prev, [key]: value };
    });
  }, []);

  /** 更新单个参数 */
  const updateParam = useCallback((index: number, value: ParamDef) => {
    setPipelineDef(prev => {
      if (!prev) return prev;
      const params = [...(prev.params || [])];
      params[index] = value;
      return { ...prev, params };
    });
  }, []);

  /** 添加参数 */
  const addParam = useCallback((value: ParamDef) => {
    setPipelineDef(prev => {
      if (!prev) return prev;
      return { ...prev, params: [...(prev.params || []), value] };
    });
  }, []);

  /** 删除参数 */
  const removeParam = useCallback((index: number) => {
    setPipelineDef(prev => {
      if (!prev) return prev;
      const params = (prev.params || []).filter((_, i) => i !== index);
      return { ...prev, params: params.length > 0 ? params : undefined };
    });
  }, []);

  /** 更新环境变量 */
  const updateEnv = useCallback((key: string, value: string | undefined) => {
    setPipelineDef(prev => {
      if (!prev) return prev;
      const env = { ...(prev.env || {}) };
      if (value === undefined) {
        delete env[key];
      } else {
        env[key] = value;
      }
      return { ...prev, env: Object.keys(env).length > 0 ? env : undefined };
    });
  }, []);

  /** 更新单个步骤 */
  const updateStep = useCallback((index: number, step: StepDef) => {
    setPipelineDef(prev => {
      if (!prev) return prev;
      const steps = [...prev.steps];
      steps[index] = step;
      return { ...prev, steps };
    });
  }, []);

  /** 添加步骤 */
  const addStep = useCallback((step: StepDef, position?: number) => {
    setPipelineDef(prev => {
      if (!prev) return prev;
      const steps = [...prev.steps];
      if (position !== undefined && position >= 0 && position <= steps.length) {
        steps.splice(position, 0, step);
      } else {
        steps.push(step);
      }
      return { ...prev, steps };
    });
  }, []);

  /** 删除步骤 */
  const removeStep = useCallback((index: number) => {
    setPipelineDef(prev => {
      if (!prev) return prev;
      return { ...prev, steps: prev.steps.filter((_, i) => i !== index) };
    });
  }, []);

  /** 复制步骤 */
  const duplicateStep = useCallback((index: number) => {
    setPipelineDef(prev => {
      if (!prev) return prev;
      const steps = [...prev.steps];
      const original = steps[index];
      const copy: StepDef = {
        ...JSON.parse(JSON.stringify(original)),
      };
      // 重命名避免重名
      if ('name' in copy && typeof copy.name === 'string') {
        copy.name = `${copy.name}-copy`;
      }
      steps.splice(index + 1, 0, copy);
      return { ...prev, steps };
    });
  }, []);

  /** 重新排序步骤 */
  const reorderSteps = useCallback((fromIndex: number, toIndex: number) => {
    setPipelineDef(prev => {
      if (!prev) return prev;
      const steps = [...prev.steps];
      const [moved] = steps.splice(fromIndex, 1);
      steps.splice(toIndex, 0, moved);
      return { ...prev, steps };
    });
  }, []);

  /** 填充完整 PipelineDef（从模板创建时） */
  const loadFromObject = useCallback((def: PipelineDef) => {
    setPipelineDef(def);
    setParseError(null);
  }, []);

  const valid = useMemo(() => !parseError && !!pipelineDef?.steps?.length, [parseError, pipelineDef]);

  return {
    pipelineDef,
    parseError,
    valid,
    syncFromYaml,
    toYaml,
    updateMeta,
    updateParam,
    addParam,
    removeParam,
    updateEnv,
    updateStep,
    addStep,
    removeStep,
    duplicateStep,
    reorderSteps,
    loadFromObject,
  };
}
