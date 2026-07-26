import React from 'react';
import { Card } from 'antd';
import PipelineHelpContent from '../components/PipelineHelpContent';

const PipelineHelp: React.FC = () => {
  return (
    <Card size="small">
      <PipelineHelpContent />
    </Card>
  );
};

export default PipelineHelp;
