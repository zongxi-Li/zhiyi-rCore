<template>
  <section class="guest-watch" aria-label="Guest 文件巡检">
    <div class="guest-watch__bar">
      <span role="status">{{ label }}</span>
      <button v-if="inProgress" type="button" :disabled="working" @click="cancel">停止巡检</button>
      <button v-else-if="fileId && supported" type="button" :disabled="working || reportInProgress" @click="start">启动巡检</button>
    </div>
    <div v-if="error" class="guest-watch__bar" role="alert">
      <span>{{ error }}</span>
      <button type="button" :disabled="working" @click="status">刷新状态</button>
    </div>
    <dl v-if="task?.state === 'triggered'" class="guest-watch__details">
      <div><dt>文件版本</dt><dd>{{ task.version }}</dd></div>
      <div><dt>Guest 等待</dt><dd>{{ task.wait_ms }} ms</dd></div>
      <div><dt>进程实例</dt><dd>PID {{ task.pid }} / {{ task.instance }}</dd></div>
      <div><dt>等待前 → 恢复后调度</dt><dd>{{ task.dispatches_before_wait }} → {{ task.dispatches_after_resume }}</dd></div>
      <div v-if="task.report_state"><dt>巡检报告</dt><dd>{{ reportLabel }}</dd></div>
      <div v-if="task.worker_instance"><dt>Worker 读取凭证</dt><dd>实例 {{ task.worker_instance }} · 句柄 {{ task.worker_handle }} · {{ task.worker_bytes_read }} 字节</dd></div>
      <div v-if="task.worker_context_sequence"><dt>Worker 上下文序号</dt><dd>{{ task.worker_context_sequence }}</dd></div>
      <div v-if="task.report_name && task.report_file_id">
        <dt>Agent 文件</dt>
        <dd><button type="button" @click="emit('open-report', task.report_name, task.report_file_id)">{{ task.report_name }}</button></dd>
      </div>
    </dl>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { apiUrl, localFetch } from '@/platform/api'

interface WatchState {
  state: 'idle' | 'starting' | 'waiting' | 'triggered' | 'failed' | 'cancelled'
  watch_id?: number
  boot_id?: string
  file_id?: number
  pid?: number
  instance?: number
  version?: number
  wait_ms?: number
  dispatches_before_wait?: number
  dispatches_after_resume?: number
  report_state?: 'waiting' | 'reading' | 'analyzing' | 'writing' | 'completed' | 'failed' | 'cancelled'
  report_name?: string
  report_file_id?: number
  report_error?: string
  verdict?: string
  worker_instance?: number
  worker_handle?: number
  worker_bytes_read?: number
  worker_context_sequence?: number
}

const props = defineProps<{ active: boolean; fileId?: number; generateReport: boolean }>()
const emit = defineEmits<{ 'report-ready': []; 'open-report': [name: string, fileId: number] }>()
const task = ref<WatchState>()
const working = ref(false)
const error = ref('')
const supported = ref(true)
const lifetime = new AbortController()
let timer: ReturnType<typeof setTimeout> | undefined
const inProgress = computed(() => task.value?.state === 'starting' || task.value?.state === 'waiting')
const reportInProgress = computed(() => ['reading', 'analyzing', 'writing'].includes(task.value?.report_state ?? '')
  || (task.value?.state === 'triggered' && task.value.report_state === 'waiting'))
const reportLabel = computed(() => {
  const current = task.value
  if (!current?.report_state) return ''
  if (current.report_state === 'failed') return current.report_error || '报告生成失败'
  if (current.report_state === 'completed') return `已写入 · ${current.verdict}`
  return { waiting: '等待模型处理', reading: '读取 Guest 文件', analyzing: '模型判断中', writing: '正在写入 Guest', cancelled: '已取消' }[current.report_state]
})
const label = computed(() => {
  if (!supported.value) return '当前 Guest 尚未启用文件巡检'
  const current = task.value
  if (!current || current.state === 'idle') return '文件变更巡检'
  const captions = { starting: '正在启动', waiting: '等待变更', triggered: '已由文件变更唤醒', failed: '巡检失败', cancelled: '已停止' }
  return `文件 #${current.file_id} · ${captions[current.state]}`
})

async function request(method: 'GET' | 'POST' | 'DELETE', suffix = '', body?: { file_id: number; generate_report: boolean }) {
  if (working.value) return
  clearTimeout(timer)
  error.value = ''
  working.value = true
  try {
    const response = await localFetch(apiUrl(`/ai/chat/guest-file-watch${suffix}`), {
      method,
      headers: body ? { 'Content-Type': 'application/json' } : undefined,
      body: body ? JSON.stringify(body) : undefined,
      signal: lifetime.signal,
    })
    if (method === 'GET' && (response.status === 404 || response.status === 501)) {
      supported.value = false
      task.value = undefined
      return
    }
    const data = await response.json()
    if (!response.ok) throw new Error(data?.detail?.message ?? `巡检请求失败（HTTP ${response.status}）`)
    supported.value = true
    if (task.value?.boot_id && data.boot_id !== task.value.boot_id) error.value = 'Guest 已重启，旧巡检已失效'
    const previous = task.value
    task.value = data
    if (data.report_state === 'completed' && (previous?.watch_id !== data.watch_id || previous?.report_state !== 'completed')) emit('report-ready')
  } catch (cause) {
    if (!lifetime.signal.aborted) error.value = cause instanceof Error ? cause.message : '巡检请求失败'
  } finally {
    working.value = false
    if (props.active && (inProgress.value || reportInProgress.value) && !error.value && !lifetime.signal.aborted) timer = setTimeout(status, 500)
  }
}

const status = () => request('GET')
const start = () => props.fileId && request('POST', '', { file_id: props.fileId, generate_report: props.generateReport })
const cancel = () => request('DELETE', `/${task.value?.watch_id}?boot_id=${encodeURIComponent(task.value?.boot_id ?? '')}`)

watch(() => props.active, active => {
  clearTimeout(timer)
  if (active) void status()
}, { immediate: true })
onBeforeUnmount(() => {
  lifetime.abort()
  clearTimeout(timer)
})
</script>

<style scoped>
.guest-watch { margin: 0 12px 8px; border: 1px solid var(--border-light); border-radius: 6px; color: var(--text-secondary); font-size: 12px; }
.guest-watch__bar { display: flex; justify-content: space-between; align-items: center; gap: 8px; padding: 6px 9px; }
.guest-watch__bar[role='alert'] { color: var(--danger, #dc6464); }
.guest-watch button { padding: 3px 7px; border: 1px solid var(--border-light); border-radius: 4px; color: var(--text-primary); background: var(--bg-input); cursor: pointer; }
.guest-watch__details { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 5px 10px; margin: 0; padding: 2px 9px 9px; }
.guest-watch__details dd { margin: 0; color: var(--text-primary); }
</style>
