import type { ExecutionSummaryLike } from './executionSummary'

export interface MonitorTrace {
  primary_pid: number
  pid: number
  instance: number
  event: string
  event_source: number
  wait_ms: number
  dispatches_at_wait: number
  dispatches_at_wake: number
  wakeups: number
  match_count: number
  file_id?: number
  monitor_context_sequence?: number
  context?: {
    sequence: number
    tool_id: number
    errno: number
    version: number
    timestamp_ms: number
    domain_id: number
    generation: number
  }
}

export interface ExecutionSummaryItem extends ExecutionSummaryLike {
  status: string
  description: string
  durationMs?: number
  activity?: {
    status?: string
    summary?: string
    errorCode?: string
    kernelEvidence?: Record<string, unknown>
    monitorTrace?: MonitorTrace
  }
}

export interface Message {
  id: string
  role: 'user' | 'assistant'
  content: string
  executionSummary?: ExecutionSummaryItem[]
}
