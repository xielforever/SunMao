import React from 'react';
import { Typography, Table, Tag, Collapse, Alert } from 'antd';
import { tintStyle, palette, tokens } from '../theme';
import {
  TOP_LEVEL_FIELDS,
  PARAM_FIELDS,
  BUILTIN_VARS,
  COMMON_FIELDS,
  SUBSTITUTION_NOTES,
  VALIDATION_RULES,
  STEP_DOCS,
  SSH_SUBSTRUCTS,
  END_TO_END_EXAMPLES,
  DSL_FUNCTIONS,
  DSL_NOTES,
  type FieldDoc,
} from '../pages/pipelineHelpData';

const { Title, Paragraph, Text } = Typography;

const fieldColumns = [
  { title: '字段', dataIndex: 'name', key: 'name', width: 170, render: (v: string) => <Text code>{v}</Text> },
  { title: '类型', dataIndex: 'type', key: 'type', width: 165, render: (v: string) => <Text type="secondary">{v}</Text> },
  {
    title: '必填',
    dataIndex: 'required',
    key: 'required',
    width: 68,
    render: (v: boolean) => (
      <Tag bordered={false} style={tintStyle(v ? 'red' : 'gray')}>
        {v ? '是' : '否'}
      </Tag>
    ),
  },
  {
    title: '默认',
    dataIndex: 'default',
    key: 'default',
    width: 90,
    render: (v?: string) => (v ? <Text code>{v}</Text> : '-'),
  },
  { title: '说明', dataIndex: 'desc', key: 'desc' },
];

const FieldTable: React.FC<{ data: FieldDoc[] }> = ({ data }) => (
  <Table
    size="small"
    rowKey="name"
    scroll={{ x: 600 }}
    columns={fieldColumns}
    dataSource={data}
    pagination={false}
    style={{ marginBottom: 12 }}
  />
);

const CodeBlock: React.FC<{ code: string }> = ({ code }) => (
  <pre
    style={{
      background: 'rgba(255, 255, 255, 0.6)',
      border: `1px solid ${palette.glassBorder}`,
      padding: 12,
      borderRadius: tokens.radiusSm,
      overflowX: 'auto',
      fontSize: 12,
      lineHeight: 1.5,
      margin: '8px 0',
    }}
  >
    <code>{code}</code>
  </pre>
);

/** Pipeline 语法参考正文，供帮助页与编辑器 Drawer 共用 */
const PipelineHelpContent: React.FC = () => {
  return (
    <Typography>
      <Title level={4}>Pipeline 语法参考</Title>
      <Paragraph type="secondary">
        Pipeline 使用 YAML 定义，包含顶层字段与步骤列表。所有字段执行前支持 <Text code>{'${VAR}'}</Text> 环境变量替换。
      </Paragraph>

      <Title level={5}>顶层字段</Title>
      <FieldTable data={TOP_LEVEL_FIELDS} />

      <Title level={5}>构建参数 params</Title>
      <Paragraph type="secondary">声明的参数在触发时校验并注入为环境变量，可在任意字段用 ${'{NAME}'} 引用。</Paragraph>
      <FieldTable data={PARAM_FIELDS} />

      <Title level={5}>内置变量</Title>
      <Table
        size="small"
        rowKey="name"
        scroll={{ x: 520 }}
        pagination={false}
        style={{ marginBottom: 12 }}
        columns={[
          { title: '变量', dataIndex: 'name', key: 'name', width: 200, render: (v: string) => <Text code>{v}</Text> },
          { title: '说明', dataIndex: 'desc', key: 'desc' },
        ]}
        dataSource={BUILTIN_VARS}
      />
      <Alert
        type="info"
        showIcon
        style={{ marginBottom: 12 }}
        message="变量替换与注入顺序"
        description={
          <ul style={{ margin: 0, paddingLeft: 18 }}>
            {SUBSTITUTION_NOTES.map((n, i) => (
              <li key={i}>{n}</li>
            ))}
          </ul>
        }
      />

      <Title level={5}>公共字段（所有 step 通用）</Title>
      <FieldTable data={COMMON_FIELDS} />

      <Title level={5}>步骤类型</Title>
      <Collapse
        style={{ marginBottom: 12 }}
        items={STEP_DOCS.map((step) => ({
          key: step.type,
          label: (
            <span>
              <Text code>{step.type}</Text> · {step.title}{' '}
              <Tag bordered={false} style={tintStyle('blue')}>
                {step.stage}
              </Tag>
            </span>
          ),
          children: (
            <div>
              <Paragraph type="secondary">{step.summary}</Paragraph>
              <FieldTable data={step.fields} />
              {step.type === 'ssh_deploy' &&
                SSH_SUBSTRUCTS.map((sub) => (
                  <div key={sub.title}>
                    <Text strong>{sub.title}</Text>
                    <FieldTable data={sub.fields} />
                  </div>
                ))}
              <Text strong>示例</Text>
              <CodeBlock code={step.example} />
            </div>
          ),
        }))}
      />

      <Title level={5}>端到端示例</Title>
      <Collapse
        style={{ marginBottom: 12 }}
        items={END_TO_END_EXAMPLES.map((ex, i) => ({
          key: String(i),
          label: ex.title,
          children: <CodeBlock code={ex.yaml} />,
        }))}
      />

      <Title level={5}>校验规则速查</Title>
      <ul style={{ paddingLeft: 18 }}>
        {VALIDATION_RULES.map((r, i) => (
          <li key={i}>{r}</li>
        ))}
      </ul>

      <Title level={5}>DSL 内置函数 / 过滤器</Title>
      <Paragraph type="secondary">
        所有 DSL 构件（render_template / 增强 when / for_each.items）共用同一份白名单函数库：
      </Paragraph>
      <Table
        size="small"
        pagination={false}
        scroll={{ x: 560 }}
        rowKey="name"
        dataSource={DSL_FUNCTIONS}
        columns={[
          { title: '名称', dataIndex: 'name', key: 'name', width: 180, render: (v: string) => <Text code>{v}</Text> },
          { title: '说明', dataIndex: 'desc', key: 'desc' },
          { title: '示例', dataIndex: 'example', key: 'example', render: (v: string) => <Text code>{v}</Text> },
        ]}
      />

      <Title level={5} style={{ marginTop: 12 }}>DSL 设计边界</Title>
      <ul style={{ paddingLeft: 18 }}>
        {DSL_NOTES.map((n, i) => (
          <li key={i}>{n}</li>
        ))}
      </ul>
    </Typography>
  );
};

export default PipelineHelpContent;
