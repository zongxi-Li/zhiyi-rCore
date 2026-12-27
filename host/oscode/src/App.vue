<template>
  <div class="workbench" :class="{ 'is-desktop': desktop }">
    <header class="titlebar">
      <div class="identity">
        <img src="/wreath-logo.webp" alt="" />
        <strong>OScode</strong>
        <span class="identity-divider"></span>
        <span>rCore</span>
      </div>
      <div class="titlebar-actions">
        <button class="connection" :class="guest.status" type="button" @click="checkGuest"
          :title="guest.error || (guest.boot_id ? 'Boot ' + guest.boot_id : '检查 Guest 连接')">
          <i></i>{{ connectionLabel }}
        </button>
        <button v-if="desktop" class="icon-button external-button" type="button" title="在浏览器打开"
          aria-label="在浏览器打开" @click="desktop.openBrowser()"><ElIcon><TopRight /></ElIcon></button>
      </div>
    </header>

    <main class="workspace">
      <section class="chat" aria-label="OScode 对话">
        <header class="section-header">
          <div class="section-identity"><ElIcon><ChatDotRound /></ElIcon><h1>对话</h1></div>
          <button class="quiet-button" type="button" :disabled="!messages.length && !draft" @click="newChat">
            <ElIcon><Plus /></ElIcon>新对话
          </button>
        </header>

        <div ref="timeline" class="timeline" :class="{ 'has-messages': messages.length }" aria-live="polite">
          <div v-if="!messages.length" class="chat-home">
            <img class="hero-logo" src="/wreath-logo.webp" alt="" />
            <h2>rCore Guest</h2>
            <p>{{ model ? '向 OScode 提问，或在右侧打开 Guest 工具。' : '使用终端运行 Guest 程序，或浏览 Guest 文件。' }}</p>
            <div class="quick-actions">
              <button v-if="model" type="button" @click="fillExample()"><ElIcon><Connection /></ElIcon>巡检示例</button>
              <button type="button" @click="tab = 'terminal'"><ElIcon><Monitor /></ElIcon>打开终端</button>
              <button type="button" @click="tab = 'files'"><ElIcon><FolderOpened /></ElIcon>浏览文件</button>
            </div>
          </div>
          <div v-else class="messages">
            <article v-for="message in messages" :key="message.id" class="message" :class="message.role">
              <header>{{ message.role === 'user' ? '你' : 'OScode' }}</header>
              <p v-if="message.content">{{ message.content }}</p>
              <p v-else-if="streaming && message === messages.at(-1)" class="subtle">正在处理…</p>
              <button v-if="message.team" class="quiet-button trace-link" type="button"
                @click="selectedTeamId = message.id; tab = 'team'">
                <ElIcon><Connection /></ElIcon>团队 #{{ message.team.team }}
              </button>
              <button v-if="message.executionSummary?.length" class="quiet-button trace-link" type="button" @click="tab = 'trace'">
                <ElIcon><Cpu /></ElIcon>{{ message.executionSummary.length }} {{ message.team ? '条执行记录' : '次内核调用' }}
              </button>
            </article>
            <section v-if="approval" class="approval" aria-label="内核操作审批">
              <strong>允许本次 Guest 操作？</strong><code>{{ approval.tool }}</code>
              <pre>{{ JSON.stringify(approval.arguments, null, 2) }}</pre>
              <div class="approval-actions">
                <button class="quiet-button" type="button" :disabled="deciding" @click="decide(false)">拒绝</button>
                <button class="primary-button" type="button" :disabled="deciding" @click="decide(true)">允许一次</button>
              </div>
            </section>
          </div>
        </div>

        <div class="composer-area">
          <p v-if="error" class="error" role="alert">{{ error }}</p>
          <form class="composer" @submit.prevent="send">
            <textarea ref="editor" v-model="draft" rows="2" maxlength="24000" aria-label="消息"
              :placeholder="model ? '告诉 OScode 你想在 Guest 中做什么' : '配置模型后即可开始对话'"
              :disabled="!model" @keydown="composerKey" />
            <footer>
              <span class="composer-model" :title="model || '在 model.env 中配置模型'">
                <ElIcon><Cpu /></ElIcon>{{ model || '模型未配置' }}
              </span>
              <button v-if="streaming" type="button" class="quiet-button" @click="stop">停止</button>
              <button v-else class="primary-button send" type="submit" aria-label="发送"
                :disabled="!draft.trim() || !model || guest.status !== 'connected'"><ElIcon><Top /></ElIcon></button>
            </footer>
          </form>
        </div>
      </section>

      <aside class="tools-pane" aria-label="rCore 工作区">
        <header class="section-header tools-header">
          <div class="section-identity"><ElIcon><Grid /></ElIcon><h2>工作区</h2></div>
          <nav role="tablist" aria-label="Guest 工具">
            <button v-for="item in tabs" :id="'tab-' + item.id" :key="item.id" type="button" role="tab"
              :aria-controls="'panel-' + item.id" :aria-selected="tab === item.id"
              @click="tab = item.id"><ElIcon><component :is="item.icon" /></ElIcon>{{ item.label }}</button>
          </nav>
        </header>
        <div id="panel-terminal" v-show="tab === 'terminal'" class="pane" role="tabpanel" aria-labelledby="tab-terminal">
          <GuestTerminal :active="tab === 'terminal'" />
        </div>
        <div id="panel-files" v-show="tab === 'files'" class="pane" role="tabpanel" aria-labelledby="tab-files">
          <GuestFileExplorer ref="fileExplorer" :active="tab === 'files'" :streaming="streaming" :generate-report="!!model" />
        </div>
        <div id="panel-team" v-show="tab === 'team'" class="pane" role="tabpanel" aria-labelledby="tab-team">
          <TeamPanel :latest="selectedTeam" :model="model" :demo="patrolDemo"
            :patrol="selectedMessage?.patrol" :previous="selectedMessage?.previousTeam"
            :same-boot="guest.status === 'connected' && selectedTeam?.boot === guest.boot_id"
            @report="openTeamReport" @example="fillExample" />
        </div>
        <div id="panel-trace" v-show="tab === 'trace'" class="pane" role="tabpanel" aria-labelledby="tab-trace">
          <KernelTracePanel :messages="messages" />
        </div>
      </aside>
    </main>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import { ChatDotRound, Connection, Cpu, FolderOpened, Grid, Monitor, Plus, Top, TopRight } from '@element-plus/icons-vue'
import GuestFileExplorer from './components/GuestFileExplorer.vue'
import GuestTerminal from './components/GuestTerminal.vue'
import TeamPanel from './components/TeamPanel.vue'
import KernelTracePanel from './components/KernelTracePanel.vue'
import { localFetch, request } from './platform/api'
import { mergeExecutionSummary } from './features/chat/executionSummary'
import type { Message, MonitorTrace, PatrolSnapshot, TeamSnapshot } from './features/chat/types'

const desktop = (window as Window & { oscodeDesktop?: { openBrowser: () => Promise<void> } }).oscodeDesktop
const tabs = [
  { id: 'terminal', label: '终端', icon: Monitor },
  { id: 'files', label: '文件', icon: FolderOpened },
  { id: 'team', label: '协作', icon: Connection },
  { id: 'trace', label: '内核轨迹', icon: Cpu },
] as const
const tab = ref<typeof tabs[number]['id']>('terminal')
const model = ref<string | null>(null)
const guest = ref<{ status: 'checking' | 'connected' | 'offline'; boot_id?: string; error?: string }>({ status: 'checking' })
const timeline = ref<HTMLElement>()
const messages = ref<Message[]>([])
const selectedTeamId = ref('')
const patrolDemo = ref(false)
const selectedMessage = computed(() => messages.value.find(m => m.id === selectedTeamId.value))
const selectedTeam = computed(() => selectedMessage.value?.team)
const draft = ref('')
const error = ref('')
const streaming = ref(false)
const deciding = ref(false)
const checking = ref(false)
let timer: ReturnType<typeof setInterval> | undefined
let current: AbortController | undefined

type Approval = { type: 'approval'; id: string; tool: string; arguments: Record<string, unknown> }
type StreamEvent = Approval | { type: 'patrol'; snapshot: PatrolSnapshot } | { type: 'team'; snapshot: TeamSnapshot } | { type: 'delta'; content: string } | { type: 'error'; message: string } |
  { type: 'done' } |
  { type: 'tool'; id: string; tool: string; status: string; error?: string; duration_ms?: number;
    evidence?: Record<string, unknown> & { monitorTrace?: MonitorTrace } }
const approval = ref<Approval>()

const connectionLabel = computed(() => ({
  checking: '正在连接', connected: 'Guest 已连接', offline: 'Guest 未连接',
})[guest.value.status])

async function checkGuest() {
  if (checking.value) return
  checking.value = true
  try {
    guest.value = await request('/ai/chat/guest-workspace')
  } catch {
    guest.value = { status: 'offline' }
  } finally {
    checking.value = false
  }
}

onMounted(async () => {
  void checkGuest()
  timer = setInterval(checkGuest, 6000)
  try {
    const config = await request<{ model: string | null; patrol_demo?: boolean }>('/api/model')
    model.value = config.model
    patrolDemo.value = !!config.patrol_demo
  } catch (cause) {
    error.value = cause instanceof Error ? cause.message : '无法读取模型设置'
  }
})
onBeforeUnmount(() => {
  clearInterval(timer)
  stop()
})

const fileExplorer = ref<InstanceType<typeof GuestFileExplorer>>()
const editor = ref<HTMLTextAreaElement>()

function fillExample(patrol = false) {
  if (streaming.value) return
  if (!draft.value.trim()) draft.value = patrol ? '/team-watch-demo 演示 scheduler 告警巡检并保存报告' : '/team-save 检查 scheduler 相关文件中的告警并保存报告'
  editor.value?.focus()
}

async function openTeamReport(report: NonNullable<TeamSnapshot['report']>) {
  const boot = selectedTeam.value?.boot
  await checkGuest()
  if (guest.value.status !== 'connected' || !boot || boot !== guest.value.boot_id) return
  tab.value = 'files'
  fileExplorer.value?.openReport(report.name, report.file_id)
}

function stop() {
  current?.abort()
}

function newChat() {
  stop()
  current = undefined
  streaming.value = false
  approval.value = undefined
  messages.value = []
  draft.value = ''
  error.value = ''
}

function composerKey(event: KeyboardEvent) {
  if (event.key === 'Enter' && !event.shiftKey && !event.isComposing) {
    event.preventDefault()
    void send()
  }
}

function follow() {
  void nextTick(() => timeline.value?.scrollTo({ top: timeline.value.scrollHeight }))
}

function applyEvent(event: StreamEvent, assistant: Message) {
  if (event.type === 'patrol') {
    if (!assistant.patrol) {
      selectedTeamId.value = assistant.id
      tab.value = 'team'
    }
    assistant.patrol = event.snapshot
  }
  if (event.type === 'team') {
    if (!assistant.team) {
      selectedTeamId.value = assistant.id
      tab.value = 'team'
    }
    if (assistant.team && assistant.team.team !== event.snapshot.team) assistant.previousTeam = assistant.team
    assistant.team = event.snapshot
  }
  if (event.type === 'delta') assistant.content += event.content
  if (event.type === 'error') error.value = event.message
  if (event.type === 'approval' || event.type === 'tool') {
    const { id, tool } = event
    const isApproval = event.type === 'approval'
    const status = isApproval ? 'approval_required' : event.status
    if (isApproval) approval.value = event
    else if (approval.value?.id === id) approval.value = undefined
    const { monitorTrace, ...kernelEvidence } = isApproval ? {} : event.evidence || {}
    assistant.executionSummary = mergeExecutionSummary(assistant.executionSummary, {
      stage: 'tool:' + tool + ':' + id, status, description: tool,
      durationMs: isApproval ? undefined : event.duration_ms,
      activity: { status, errorCode: isApproval ? undefined : event.error, kernelEvidence, monitorTrace },
    })
  }
  follow()
}

async function decide(allow: boolean) {
  const pending = approval.value
  if (!pending || deciding.value) return
  deciding.value = true
  try {
    await request('/api/chat/approvals/' + pending.id, {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ allow }),
    })
    if (approval.value?.id === pending.id) approval.value = undefined
  } catch (cause) {
    error.value = cause instanceof Error ? cause.message : '审批提交失败'
  } finally {
    deciding.value = false
  }
}

async function send() {
  const content = draft.value.trim()
  if (!content || !model.value || streaming.value || guest.value.status !== 'connected') return
  const controller = new AbortController()
  current = controller
  streaming.value = true
  error.value = ''
  draft.value = ''
  messages.value.push({ id: crypto.randomUUID(), role: 'user', content })
  const history = messages.value.filter(message => message.content).slice(-60)
    .map(({ role, content }) => ({ role, content }))
  while (history.length > 1 && history.reduce((count, turn) => count + turn.content.length, 0) > 64000) history.shift()
  messages.value.push({ id: crypto.randomUUID(), role: 'assistant', content: '' })
  const assistant = messages.value.at(-1)!
  follow()
  try {
    const response = await localFetch('/api/chat', {
      method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ messages: history }), signal: controller.signal,
    })
    if (!response.ok || !response.body) {
      const payload = await response.json().catch(() => ({}))
      throw new Error(payload.detail?.message || '模型请求失败（HTTP ' + response.status + '）')
    }

    const reader = response.body.pipeThrough(new TextDecoderStream()).getReader()
    let buffer = ''
    let finished = false
    try {
      for (;;) {
        const { value, done } = await reader.read()
        if (done) break
        buffer += value
        const events = buffer.split('\n\n')
        buffer = events.pop() || ''
        for (const block of events) {
          if (!block.startsWith('data: ')) continue
          if (current !== controller) return
          const event = JSON.parse(block.slice(6)) as StreamEvent
          finished ||= event.type === 'done' || event.type === 'error'
          applyEvent(event, assistant)
        }
      }
    } finally {
      await reader.cancel().catch(() => undefined)
      reader.releaseLock()
    }
    if (!finished) throw new Error('对话连接中断，请重试')
  } catch (cause) {
    if (!controller.signal.aborted) error.value = cause instanceof Error ? cause.message : '对话请求失败'
  } finally {
    if (assistant.patrol && !assistant.patrol.reaped) assistant.patrol.state = 'disconnected'
    if (assistant.team?.state === 'running') assistant.team.state = 'disconnected'
    if (current === controller) {
      current = undefined
      streaming.value = false
      approval.value = undefined
    }
  }
}
</script>
