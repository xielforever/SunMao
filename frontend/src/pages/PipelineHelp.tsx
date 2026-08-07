import React from 'react';
import { Card } from 'antd';
import PipelineHelpContent from '../components/PipelineHelpContent';

const PipelineHelp: React.FC = () => {
  return (
    <div>
      <h2 className="sm-page-title" style={{ marginBottom: 16 }}>Pipeline 语法帮助</h2>
      <Card size="small" className="sm-glass">
        <PipelineHelpContent />
      </Card>
    </div>
  );
};

export default PipelineHelp;
