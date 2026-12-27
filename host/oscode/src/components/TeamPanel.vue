<template>
  <section class="team-panel" aria-label="团队协作">
    <div v-if="patrol" class="patrol">
      <div class="row">
        <b>文件监听 · PID {{ patrol.pid }}</b>
        <span>{{ patrol.reaped ? '已回收' : patrol.state === 'disconnected' ? '回收未确认' : '监听中' }}</span>
      </div>
      <p>文件 #{{ patrol.file_id }} · v{{ patrol.version }} · {{ status[patrol.status] }}</p>
      <div v-if="previous && latest" class="rounds">
        <button v-for="(item, i) in [previous, latest]" :key="item.team" type="button"
          :aria-pressed="snapshot?.team === item.team" @click="showPrevious = i === 0">
          第 {{ i + 1 }} 次 · 团队 #{{ item.team }}
        </button>
      </div>
    </div>
    <div v-if="!snapshot && !patrol" class="empty">
      <ElIcon><Connection /></ElIcon>
      <h3>查看智能体协作</h3>
      <p>在对话中用 /team 检索或检查告警，用 /team-save 生成报告。审批后可在这里查看进程和消息回执。</p>
      <button v-if="model" class="primary-button" @click="$emit('example', false)">填入巡检示例</button>
      <button v-if="model && demo" class="primary-button demo" @click="$emit('example', true)">演示告警触发组队</button>
    </div>
    <template v-if="snapshot">
      <header class="heading">
        <div><span>团队 #{{ snapshot.team }}</span><h3>{{ titles[snapshot.intent] }}</h3></div>
        <strong :class="snapshot.state">{{ states[snapshot.state] }}</strong>
      </header>
      <div class="model"><ElIcon><Cpu /></ElIcon> 宿主模型 <code>{{ model }}</code></div>
      <div class="route">Bridge <span>↓</span> rCore Guest</div>
      <ol aria-label="智能体执行记录">
        <li v-for="m in snapshot.members" :key="m.instance"
          :class="{ ok: m.released && m.exit_code === 0, fault: m.exit_code != null && m.exit_code !== 0 }">
          <span class="node"><ElIcon><component :is="roles[m.role].icon" /></ElIcon></span>
          <div class="member">
            <div class="row">
              <b>{{ roles[m.role].title }}<template v-if="m.role === 'summary' && snapshot.retried && m.instance !== snapshot.retried"> · 重试</template></b>
              <span class="state">{{ phase(m) }}</span>
            </div>
            <code>Domain {{ m.domain_id }}　PID {{ m.pid }}　实例 {{ m.instance }}</code>
            <div class="rights">{{ roles[m.role].scope }}</div>
            <div v-if="m.role === 'audit' && snapshot.message_id" class="receipt">
              <ElIcon><Connection /></ElIcon> IPC #{{ snapshot.message_id }} · 检索 → 复核
            </div>
            <div v-if="snapshot.retried === m.instance" class="retry">退出码 {{ m.exit_code }} · 保留复核结果</div>
          </div>
        </li>
      </ol>
      <p v-if="snapshot.state === 'disconnected'">未收到最终回执，无法确认资源是否全部释放。</p>
      <div v-if="snapshot.summary" class="numbers">
        <div v-for="entry in counts" :key="entry.label"><span>{{ entry.label }}</span><b>{{ entry.value }}</b></div>
      </div>
      <p v-if="snapshot.partial">只统计前 4 个匹配文件。</p>
      <button v-if="snapshot.report && snapshot.state === 'completed'" type="button" class="file"
        :disabled="!sameBoot" @click="$emit('report', snapshot.report)">
        <ElIcon><Document /></ElIcon><code>{{ snapshot.report.name }}</code>
        <span>{{ sameBoot ? '打开报告 ↗' : 'Guest 已断开或重启' }}</span>
      </button>
      <footer>已释放 {{ snapshot.members.filter(m => m.released).length }} / {{ snapshot.members.length }} 个 Domain
        <code>Boot {{ snapshot.boot }}</code>
      </footer>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { Connection, Cpu, DataAnalysis, Document, Search, Select } from '@element-plus/icons-vue'
import type { PatrolSnapshot, TeamSnapshot } from '../features/chat/types'

const props = defineProps<{
  latest?: TeamSnapshot
  previous?: TeamSnapshot
  patrol?: PatrolSnapshot
  demo: boolean
  model: string | null
  sameBoot: boolean
}>()
const showPrevious = ref(false)
watch(() => props.latest?.team, () => { showPrevious.value = false })
const snapshot = computed(() => showPrevious.value && props.previous ? props.previous : props.latest)
const status = { ready: '正常', alert: '告警', unknown: '无法判定' }
defineEmits<{ report: [report: NonNullable<TeamSnapshot['report']>]; example: [patrol: boolean] }>()
const titles = { files: '文件检索', alerts: '告警复核', summary: '告警汇总', report: '巡检报告' }
const states = { running: '执行中', completed: '已完成', failed: '失败', cancelled: '已取消', disconnected: '跟踪中断' }
const roles = {
  search: { title: '检索', icon: Search, scope: '请求目录检索 · 传递文件引用' },
  audit: { title: '复核', icon: Select, scope: '只读候选文件 · 核对快照版本' },
  summary: { title: '汇总', icon: DataAnalysis, scope: '仅使用复核结果 · 本地统计' },
  writer: { title: '写入', icon: Document, scope: '仅写新报告 · Bridge 回读核对' },
}
const counts = computed(() => [
  { label: '告警', value: snapshot.value?.summary?.alert },
  { label: '正常', value: snapshot.value?.summary?.ready },
  { label: '无法判定', value: snapshot.value?.summary?.unknown },
])
function phase(m: TeamSnapshot['members'][number]) {
  if (m.exit_code != null && m.exit_code !== 0) return m.released ? '异常退出 · 已释放' : '异常退出'
  if (m.released) return '已释放'
  if (m.exit_code === 0) return '等待回收'
  if (snapshot.value?.state === 'disconnected') return '状态未知'
  return m.requested ? '等待模型' : '执行中'
}
</script>

<style scoped>
.demo { display: block; margin: 10px auto; }
.patrol { margin-bottom: 18px; padding: 12px; background: var(--bg-input); border-radius: 8px; }
.patrol p { margin: 6px 0 0; }
.rounds { margin-top: 10px; display: flex; flex-wrap: wrap; gap: 6px; }
.rounds button { color: inherit; background: transparent; border: 1px solid transparent; border-radius: 5px; padding: 5px; cursor: pointer; }
.rounds button[aria-pressed=true] { color: var(--accent); border-color: currentColor; }
.team-panel { width: 100%; min-width: 0; padding: 19px clamp(13px, 4%, 24px); margin-bottom: auto; font-size: 12px; color: var(--text-secondary); }
.empty { text-align: center; margin: 16% auto; max-width: 270px; line-height: 1.8; }
.empty > :first-child { font-size: 25px; color: var(--accent); }
.heading, .row, .model, .receipt, footer, .file { display: flex; align-items: center; gap: 7px; }
.heading, .row, footer { justify-content: space-between; }
h3 { margin: 4px 0 0; color: var(--text-primary); font-size: 17px; }
strong { color: #ebbd79; border-radius: 5px; padding: 4px 8px; background: #292a28; }
.completed, .ok .state { color: #9fcfa7; }
.failed, .retry, .fault .state { color: var(--danger); }
.model { margin-top: 16px; padding: 10px 12px; border-radius: 7px; background: var(--bg-input); white-space: nowrap; }
.model code { text-overflow: ellipsis; overflow: hidden; }
code { font: 11px var(--font-mono); }
.route { margin: 10px 0; font: 11px var(--font-mono); color: var(--text-muted); }
.route span { color: var(--accent); padding: 0 5px; }
ol { margin: 0; list-style: none; padding: 0; }
li { position: relative; display: flex; gap: 12px; padding: 6px 0 12px; }
li:not(:last-child)::before { position: absolute; content: ''; left: 14px; top: 36px; bottom: -6px; border-left: 1px solid #4d5349; }
.node { width: 29px; height: 29px; flex: none; border: 1px solid; border-radius: 50%; display: grid; place-items: center; font-size: 15px; color: #e0be82; }
.ok .node { color: #b4d39d; background: #263226; border-color: #546949; }
.fault .node { color: var(--danger); }
.member { flex: 1; min-width: 0; }
.member code { display: block; margin: 5px 0; color: var(--text-secondary); }
.row b { font-size: 14px; color: var(--text-primary); }
.rights, footer { color: var(--text-muted); }
.receipt, .retry { margin-top: 6px; }
.receipt { color: #a4bfde; }
.numbers { margin: 8px 0 12px; display: grid; grid-template-columns: repeat(3,1fr); background: var(--bg-input); border-radius: 7px; }
.numbers div { padding: 10px 12px; display: grid; gap: 5px; }
.numbers b { font: 600 19px var(--font-mono); color: var(--text-primary); }
.numbers div:first-child b { color: #ebbd79; }
.file { padding: 10px 12px; background: transparent; color: var(--accent); width: 100%; border: 1px solid #525e49; border-radius: 6px; }
.file:hover { background: #272e24; }
.file span { margin-left: auto; font-size: 12px; }
footer { flex-wrap: wrap; padding: 12px 0; margin-top: 10px; border-top: 1px solid var(--border-light); }
</style>
