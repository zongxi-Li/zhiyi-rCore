import type { ExecutionSummaryItem, Message } from '@/features/chat/types'
import { normalizeExecutionSummary } from './executionSummary'
import { kernelToolLabel } from '@/utils/transcript-fold'

export const kernelTraceLanes = [
  { id: 'bridge', label: 'Bridge' },
  { id: 'process', label: '进程' },
  { id: 'capability', label: '权限' },
  { id: 'file', label: '文件' },
  { id: 'context', label: '上下文' },
] as const
export type KernelTraceLane = typeof kernelTraceLanes[number]['id']
export interface KernelTraceEntry {
  id: string
  ordinal: number
  tool: string
  label: string
  lane: KernelTraceLane
  item: ExecutionSummaryItem
  evidence: Record<string, unknown>
  identity: string
  searchable: string
}

function laneFor(tool: string): KernelTraceLane {
  if (/^kernel[._]context[._]/.test(tool)) return 'context'
  if (/^kernel[._]capability[._]|^kernel[._]file[._]grant/.test(tool)) return 'capability'
  if (/^kernel[._]file[._]/.test(tool)) return 'file'
  if (/^kernel[._](agent|domain)[._]/.test(tool)) return 'process'
  return 'bridge'
}

// Each message is its own call-ID scope. Reused IDs in later turns are distinct.
export function projectKernelTrace(messages: readonly Pick<Message, 'id' | 'executionSummary'>[]): KernelTraceEntry[] {
  const entries: KernelTraceEntry[] = []
  messages.forEach((message, messageIndex) => {
    normalizeExecutionSummary(message.executionSummary).forEach((item, itemIndex) => {
      const tool = item.stage.split(':')[1] || item.approval?.toolName || ''
      const label = kernelToolLabel(tool)
      if (!label) return
      const evidence = item.activity?.kernelEvidence || {}
      const monitor = item.activity?.monitorTrace
      const context = monitor?.context
      const parts: string[] = []
      const add = (label: string, value: unknown) => {
        if (typeof value === 'number' || typeof value === 'string') parts.push(`${label} ${value}`)
      }
      add('主 PID', monitor?.primary_pid)
      add(monitor ? '执行 PID' : 'PID', monitor?.pid ?? evidence.pid)
      add('instance', monitor?.instance ?? evidence.instance)
      add('Domain', context?.domain_id ?? evidence.domain_id)
      add('generation', context?.generation ?? evidence.generation)
      const identity = parts.join(' · ')
      const entry = { id: `${messageIndex}:${message.id}:${itemIndex}`, ordinal: entries.length + 1,
        tool, label, lane: laneFor(tool), item, evidence, identity, searchable: '' }
      entry.searchable = [tool, label, identity, item.status, item.description, item.activity?.summary,
        item.activity?.errorCode, JSON.stringify(evidence), JSON.stringify(monitor)].join(' ').toLowerCase()
      entries.push(entry)
    })
  })
  return entries
}

export function kernelTraceStatus(item: ExecutionSummaryItem): { label: string; tone: string } {
  if (item.activity?.status === 'unknown' || item.activity?.errorCode === 'OUTCOME_UNKNOWN') {
    return { label: '结果待对账', tone: 'unknown' }
  }
  if (item.status === 'approval_required') return { label: '等待审批', tone: 'pending' }
  const labels: Record<string, string> = { completed: '已完成', failed: '失败', running: '执行中',
    cancelled: '已取消', interrupted: '已中断' }
  return { label: labels[item.status] || item.status || '状态未记录', tone: item.status }
}

export function traceDuration(ms: number | undefined): string {
  if (ms === undefined || !Number.isFinite(ms) || ms < 0) return '耗时未记录'
  return ms < 1000 ? `${Math.round(ms)} ms` : `${(ms / 1000).toFixed(2)} s`
}
