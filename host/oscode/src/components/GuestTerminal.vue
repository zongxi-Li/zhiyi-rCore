<template>
  <section class="guest-terminal">
    <header>
      <span role="status">{{ status }}</span>
      <button v-if="!connected" type="button" :disabled="busy" @click="connect">连接</button>
    </header>
    <div ref="surface" class="guest-terminal__surface" aria-label="rCore Guest 命令行" />
  </section>
</template>

<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import '@xterm/xterm/css/xterm.css'
import { apiUrl, localFetch } from '@/platform/api'

const props = defineProps<{ active: boolean }>()
const surface = ref<HTMLElement | null>(null)
const status = ref('未连接')
const connected = ref(false)
const busy = ref(false)
const lifetime = new AbortController()
const terminal = new Terminal({ convertEol: true, fontSize: 13, scrollback: 1500, theme: { background: '#171a1f', foreground: '#e5e9f0' } })
const fit = new FitAddon()
let pending = ''
let timer: ReturnType<typeof setTimeout> | undefined
const observer = new ResizeObserver(() => { if (props.active) fit.fit() })

async function rpc<T>(operation: string, parameters = {}): Promise<T> {
  const response = await localFetch(apiUrl(`/ai/chat/guest-terminal/${operation}`), {
    method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(parameters),
    signal: AbortSignal.any([lifetime.signal, AbortSignal.timeout(12000)]),
  })
  if (!response.ok) {
    const payload = await response.json().catch(() => null)
    throw new Error(payload?.detail?.message || `终端请求失败（HTTP ${response.status}）`)
  }
  return response.json()
}

function schedule(delay: number) {
  clearTimeout(timer)
  if (props.active && connected.value && !lifetime.signal.aborted) timer = setTimeout(exchange, delay)
}

function disconnected(message: string) {
  connected.value = false
  pending = ''
  status.value = message
}

async function exchange() {
  if (busy.value || !props.active || !connected.value) return
  busy.value = true
  let delay = 250
  try {
    const input = pending.slice(0, 32)
    const result = await rpc<{ accepted: number; closed: boolean; output_b64: string }>('exchange', { input })
    if (result.accepted < 0 || result.accepted > input.length) throw new Error('Guest 返回的输入长度无效')
    pending = pending.slice(result.accepted)
    if (result.output_b64) terminal.write(Uint8Array.from(atob(result.output_b64), value => value.charCodeAt(0)))
    if (result.closed) disconnected('Guest 终端已退出')
    delay = pending || result.output_b64 ? 35 : 250
  } catch (error) {
    disconnected(error instanceof Error ? error.message : 'Guest 终端连接中断')
  } finally {
    busy.value = false
    schedule(delay)
  }
}

async function connect() {
  busy.value = true
  status.value = '正在连接 rCore Guest…'
  try {
    const result = await rpc<{ pid: number }>('open')
    connected.value = true
    status.value = `rCore Guest · PID ${result.pid}`
    terminal.focus()
  } catch (error) {
    disconnected(error instanceof Error ? error.message : '无法连接 Guest 终端')
  } finally {
    busy.value = false
    schedule(0)
  }
}

onMounted(() => {
  terminal.loadAddon(fit)
  terminal.open(surface.value!)
  observer.observe(surface.value!)
  terminal.onData(data => {
    if (!connected.value || data.includes('\x1b') || !/^[\x08\x0a\x0d\x20-\x7e\x7f]+$/.test(data)) return
    if (pending.length + data.length > 8192) return
    pending += data
    if (!busy.value) schedule(0)
  })
})
watch(() => props.active, async active => {
  clearTimeout(timer)
  if (!active) return
  await nextTick()
  fit.fit()
  schedule(0)
})
onBeforeUnmount(() => {
  lifetime.abort()
  clearTimeout(timer)
  observer.disconnect()
  terminal.dispose()
})
</script>

<style scoped>
.guest-terminal { display: flex; flex: 1; min-height: 0; min-width: 0; flex-direction: column; }
.guest-terminal header { display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 10px 12px; color: var(--text-secondary); font-size: 12px; }
.guest-terminal button { padding: 4px 10px; border: 1px solid var(--border-light); border-radius: 5px; background: var(--bg-input); color: var(--text-primary); cursor: pointer; }
.guest-terminal__surface { flex: 1; min-height: 0; padding: 8px; background: #171a1f; overflow: hidden; }
</style>
