const groupNames: Record<string, string> = {
  system: '系统', context: '上下文', agent: 'Agent', domain: 'Domain',
  capability: 'Capability', file: '文件', fs: '根目录', shell: '终端', request: '对账', tool: '工具',
}
const operationNames: Record<string, string> = {
  ping: '连接', capabilities: '能力', query: '查询', record: '记录', list: '列出',
  info: '信息', search: '搜索', read: '读取', create: '创建', write_text: '写入',
  run: '执行', poll: '轮询', loop_trace: '唤醒轨迹',
}

export function kernelToolLabel(tool: string): string {
  const parts = tool.replace(/^kernel_/, 'kernel.').split('.')
  const [, group, operation] = parts
  if (parts[0] !== 'kernel' || !group) return ''
  return [groupNames[group] || group, operationNames[operation] || operation].filter(Boolean).join(' · ')
}
