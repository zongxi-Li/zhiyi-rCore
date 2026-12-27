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

export interface TeamSnapshot {
  team: number
  boot: string
  intent: 'files' | 'alerts' | 'summary' | 'report'
  state: 'running' | 'completed' | 'failed' | 'cancelled' | 'disconnected'
  members: Array<{
    role: 'search' | 'audit' | 'summary' | 'writer'
    pid: number
    domain_id: number
    instance: number
    generation: number
    requested: boolean
    released: boolean
    exit_code: number | null
  }>
  message_id: number
  retried?: number
  summary?: { alert: number; ready: number; unknown: number }
  report?: { name: string; file_id: number }
  partial: boolean
}

export interface PatrolSnapshot {
  pid: number
  file_id: number
  version: number
  status: 'alert' | 'ready' | 'unknown'
  state: 'waiting' | 'triggered' | 'cancelled' | 'expired' | 'disconnected'
  reaped: boolean
}

export interface Message {
  patrol?: PatrolSnapshot
  previousTeam?: TeamSnapshot
  team?: TeamSnapshot
  id: string
  role: 'user' | 'assistant'
  content: string
  executionSummary?: ExecutionSummaryItem[]
}
