<template>
  <section class="kernel-trace" aria-label="内核执行轨迹">
    <header class="kernel-trace__header">
      <div class="kernel-trace__title">
        <strong>内核执行轨迹</strong>
        <span class="kernel-trace__live" v-if="running"><i aria-hidden="true"></i>{{ running }} 项进行中</span>
      </div>
      <p class="kernel-trace__stats">当前会话 · {{ entries.length }} 次调用 · {{ failures }} 次失败</p>
    </header>
    <div class="kernel-trace__controls">
      <label class="kernel-trace__search">
        <el-icon aria-hidden="true"><Search /></el-icon>
        <input v-model="search" type="search" aria-label="搜索内核轨迹" placeholder="搜索工具、PID、Domain…" />
        <button v-if="search" type="button" aria-label="清除搜索" @click="search = ''">×</button>
      </label>
      <label class="kernel-trace__only" :class="{ 'is-on': onlyProblems }">
        <input v-model="onlyProblems" type="checkbox" />
        <span>仅异常</span>
      </label>
    </div>
    <template v-if="entries.length">
      <div class="kernel-trace__overview" aria-label="按调用顺序排列的轨迹概览">
        <div class="kernel-trace__lanes" :style="{ '--kt-cursor-num': cursorPosition }">
          <span v-if="cursorPosition !== ''" class="kernel-trace__cursor" aria-hidden="true"></span>
          <div v-for="lane in kernelTraceLanes" :key="lane.id" class="kernel-trace__lane" :class="`lane-${lane.id}`">
            <span class="kernel-trace__lane-label"><i aria-hidden="true"></i>{{ lane.label }}</span>
            <div class="kernel-trace__marks" :style="{ gridTemplateColumns: `repeat(${Math.max(visible.length, 1)}, minmax(4px, 1fr))`, minWidth: `${Math.max(visible.length, 1) * 6}px` }">
              <template v-for="entry in visible" :key="entry.id">
                <button v-if="entry.lane === lane.id" type="button" class="kernel-trace__mark"
                  :class="[`lane-${lane.id}`, `tone-${kernelTraceStatus(entry.item).tone}`, { 'is-selected': selected === entry.id }]"
                  :aria-label="`定位第 ${entry.ordinal} 次调用：${entry.label}，${kernelTraceStatus(entry.item).label}`"
                  :title="`#${entry.ordinal} ${entry.label} · ${kernelTraceStatus(entry.item).label} · ${traceDuration(entry.item.durationMs)}`"
                  @click="locate(entry.id)" />
                <span v-else aria-hidden="true" />
              </template>
            </div>
          </div>
        </div>
      </div>
      <p class="kernel-trace__note" :title="noteText"><el-icon aria-hidden="true"><InfoFilled /></el-icon><span>{{ noteText }}</span></p>
      <div class="kernel-trace__filters" aria-label="轨迹分类">
        <button v-for="lane in [{ id: 'all', label: '全部' }, ...kernelTraceLanes]" :key="lane.id"
          type="button" :class="{ 'is-active': category === lane.id }" :aria-pressed="category === lane.id" @click="category = lane.id">
          <el-icon v-if="lane.id !== 'all'" aria-hidden="true"><component :is="laneIcon(lane.id)" /></el-icon>
          <span>{{ lane.label }}</span>
        </button>
      </div>
      <div class="kernel-trace__events">
        <p v-if="!visible.length" class="kernel-trace__empty" role="status">没有匹配的轨迹记录</p>
        <details v-for="entry in visible" :key="entry.id" :ref="el => remember(entry.id, el)"
          class="kernel-trace__event" :class="[`lane-${entry.lane}`, `tone-${kernelTraceStatus(entry.item).tone}`, { 'is-open': selected === entry.id }]"
          :open="selected === entry.id">
          <summary>
            <span class="kernel-trace__rail" aria-hidden="true"><i class="kernel-trace__dot"></i></span>
            <span class="kernel-trace__chip" aria-hidden="true"><el-icon><component :is="laneIcon(entry.lane)" /></el-icon></span>
            <span class="kernel-trace__ordinal">{{ String(entry.ordinal).padStart(2, '0') }}</span>
            <span class="kernel-trace__event-main"><strong>{{ entry.label }}</strong><code>{{ entry.tool }}</code></span>
            <span class="kernel-trace__event-state"><span>{{ kernelTraceStatus(entry.item).label }}</span><small>{{ traceDuration(entry.item.durationMs) }}</small></span>
          </summary>
          <div class="kernel-trace__detail">
            <dl class="kernel-trace__rows">
              <div v-if="entry.identity" class="kernel-trace__row"><dt>身份</dt><dd class="is-mono">{{ entry.identity }}</dd></div>
              <div class="kernel-trace__row"><dt>摘要</dt><dd>{{ entry.item.activity?.summary || entry.item.description }}</dd></div>
              <div v-if="entry.item.activity?.errorCode" class="kernel-trace__row is-error"><dt>错误码</dt><dd class="is-mono">{{ entry.item.activity.errorCode }}</dd></div>
              <div class="kernel-trace__row"><dt>阶段</dt><dd class="is-mono">{{ entry.item.stage }}</dd></div>
            </dl>
            <div v-if="entry.item.activity?.monitorTrace" class="kernel-trace__monitor">
              <div><span>01 · 等待</span><strong>{{ traceDuration(entry.item.activity.monitorTrace.wait_ms) }}</strong>
                <small>调度 {{ entry.item.activity.monitorTrace.dispatches_at_wait }} → {{ entry.item.activity.monitorTrace.dispatches_at_wake }}</small>
                <small>{{ entry.item.activity.monitorTrace.dispatches_at_wait === entry.item.activity.monitorTrace.dispatches_at_wake ? '等待期间调度计数未增长' : '等待期间调度计数有变化' }}</small></div>
              <div><span>02 · 唤醒</span><strong>{{ entry.item.activity.monitorTrace.event === 'heartbeat' ? '心跳' : `文件 #${entry.item.activity.monitorTrace.event_source} 变更` }}</strong>
                <small>累计 {{ entry.item.activity.monitorTrace.wakeups }} 次</small></div>
              <div><span>03 · 查询</span><strong>命中 {{ entry.item.activity.monitorTrace.match_count }} 项</strong>
                <small v-if="entry.item.activity.monitorTrace.file_id">文件 #{{ entry.item.activity.monitorTrace.file_id }}</small></div>
            </div>
            <div v-if="entry.item.activity?.monitorTrace?.context" class="kernel-trace__context">
              <strong>Agent Context Path #{{ entry.item.activity.monitorTrace.context.sequence }}</strong>
              <span>tool {{ entry.item.activity.monitorTrace.context.tool_id }} · errno {{ entry.item.activity.monitorTrace.context.errno }} · version {{ entry.item.activity.monitorTrace.context.version }}</span>
              <span>Guest 时间 {{ entry.item.activity.monitorTrace.context.timestamp_ms }} ms · 独立于 Bridge Context</span>
            </div>
            <p v-else-if="entry.item.activity?.monitorTrace" class="kernel-trace__note">Monitor 本地上下文 #{{ entry.item.activity.monitorTrace.monitor_context_sequence }} · 旧记录未提供完整身份凭证</p>
            <dl v-if="Object.keys(entry.evidence).length" class="kernel-trace__evidence">
              <template v-for="(value, key) in entry.evidence" :key="key"><dt>{{ key }}</dt><dd>{{ formatValue(value) }}</dd></template>
            </dl>
            <p v-else-if="!entry.item.activity?.monitorTrace" class="kernel-trace__note">这条历史记录未保存结构化内核凭证，以上为调用摘要。</p>
          </div>
        </details>
      </div>
    </template>
    <div v-else class="kernel-trace__empty" role="status"><strong>等待内核执行记录</strong><p>在 rCore Guest 对话中调用内核工具后，这里会展示真实调用与 Monitor 轨迹。</p></div>
  </section>
</template>

<script setup lang="ts">
import { computed, ref, type Component } from 'vue'
import { Connection, Coordinate, Cpu, Document, InfoFilled, Key, Search } from '@element-plus/icons-vue'
import type { Message } from '@/features/chat/types'
import { kernelTraceLanes, kernelTraceStatus, projectKernelTrace, traceDuration, type KernelTraceLane } from '@/features/chat/kernelTrace'

const laneIcons: Record<KernelTraceLane, Component> = {
  bridge: Connection, process: Cpu, capability: Key, file: Document, context: Coordinate,
}
const laneIcon = (lane: string): Component => laneIcons[lane as KernelTraceLane] || Connection
const noteText = '横向按调用顺序排列，非时间比例。Host 调用记录与 Guest Monitor 采样分别展示；未采集的内核行为不作推断。'

const props = defineProps<{ messages: Pick<Message, 'id' | 'executionSummary'>[] }>()
const search = ref('')
const onlyProblems = ref(false)
const category = ref('all')
const selected = ref('')
const entries = computed(() => projectKernelTrace(props.messages))
const failures = computed(() => entries.value.filter(entry => kernelTraceStatus(entry.item).tone === 'failed').length)
const running = computed(() => entries.value.filter(entry => kernelTraceStatus(entry.item).tone === 'running').length)
const visible = computed(() => entries.value.filter(entry =>
  (category.value === 'all' || entry.lane === category.value)
  && (!onlyProblems.value || ['failed', 'unknown', 'cancelled', 'interrupted'].includes(kernelTraceStatus(entry.item).tone))
  && entry.searchable.includes(search.value.trim().toLowerCase())))
// 选中项在泳道条带中的列位置（0–1 的比例），用于绘制游标线；未选中或被筛掉时返回空串
const cursorPosition = computed<number | ''>(() => {
  const index = visible.value.findIndex(entry => entry.id === selected.value)
  if (index < 0 || !visible.value.length) return ''
  return (index + 0.5) / visible.value.length
})
const rows = new Map<string, HTMLDetailsElement>()
function remember(id: string, element: unknown) {
  if (element instanceof HTMLDetailsElement) rows.set(id, element)
  else rows.delete(id)
}
function locate(id: string) {
  selected.value = id
  const row = rows.get(id)
  if (!row) return
  row.open = true
  row.scrollIntoView?.({ block: 'nearest', behavior: 'smooth' })
  row.querySelector('summary')?.focus({ preventScroll: true })
}
const formatValue = (value: unknown) => typeof value === 'object' ? JSON.stringify(value, null, 2) : String(value)
</script>

<style scoped>
.kernel-trace {
  --kt-border: var(--wb-border-soft, var(--border-light));
  --kt-inset: var(--wb-surface-inset, var(--bg-input));
  --kt-lane: var(--text-muted);
  display: flex;
  flex: 1;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  color: var(--text-primary);
  font-size: 12px;
}
.lane-bridge { --kt-lane: #78a6d8; }
.lane-process { --kt-lane: #aa8dce; }
.lane-capability { --kt-lane: #cba365; }
.lane-file { --kt-lane: #72b2a0; }
.lane-context { --kt-lane: #8392bd; }

/* 顶部：标题 + 统计同一行，统计用等宽数字 */
.kernel-trace__header {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  justify-content: space-between;
  gap: 4px 10px;
  padding: 12px 14px 8px;
}
.kernel-trace__title { display: flex; align-items: center; gap: 8px; min-width: 0; }
.kernel-trace__header strong { font-size: 12px; font-weight: 600; }
.kernel-trace__stats { margin: 0; color: var(--text-muted); font-size: 10.5px; font-variant-numeric: tabular-nums; }
.kernel-trace__live { display: inline-flex; align-items: center; gap: 5px; color: var(--primary-color, #7da6df); font-size: 10.5px; }
.kernel-trace__live > i { width: 5px; height: 5px; border-radius: 50%; background: currentColor; animation: kt-pulse 1.4s ease-in-out infinite; }
@keyframes kt-pulse { 50% { opacity: .3; } }

/* 工具条：内嵌搜索 + 「仅异常」胶囊 */
.kernel-trace__controls { display: flex; align-items: center; gap: 8px; padding: 0 14px 10px; }
.kernel-trace__search {
  display: flex;
  flex: 1;
  align-items: center;
  gap: 6px;
  min-width: 0;
  height: 28px;
  padding: 0 8px;
  color: var(--text-muted);
  border: 1px solid transparent;
  border-radius: 6px;
  background: var(--kt-inset);
  transition: border-color 140ms ease;
}
.kernel-trace__search:focus-within { border-color: color-mix(in srgb, var(--primary-color, #7da6df) 60%, transparent); }
.kernel-trace__search input {
  width: 100%;
  min-width: 0;
  padding: 0;
  color: var(--text-primary);
  border: 0;
  outline: 0;
  background: transparent;
  font: inherit;
  font-size: 11.5px;
}
.kernel-trace__search input::placeholder { color: var(--text-muted); }
.kernel-trace__search input::-webkit-search-cancel-button { display: none; }
.kernel-trace__search button { flex: 0 0 auto; width: 16px; padding: 0; color: var(--text-secondary); border: 0; background: transparent; cursor: pointer; font-size: 14px; line-height: 1; }
.kernel-trace__only {
  display: inline-flex;
  flex: 0 0 auto;
  align-items: center;
  gap: 5px;
  height: 28px;
  padding: 0 9px;
  color: var(--text-secondary);
  border: 1px solid var(--kt-border);
  border-radius: 6px;
  cursor: pointer;
  font-size: 11px;
  user-select: none;
  transition: color 140ms ease, background 140ms ease, border-color 140ms ease;
}
.kernel-trace__only:hover { color: var(--text-primary); }
.kernel-trace__only.is-on { color: var(--danger, #df7777); border-color: color-mix(in srgb, var(--danger, #df7777) 45%, transparent); background: color-mix(in srgb, var(--danger, #df7777) 12%, transparent); }
.kernel-trace__only input { position: absolute; width: 1px; height: 1px; opacity: 0; pointer-events: none; }

/* 泳道概览：细条带 + 选中游标 */
.kernel-trace__overview {
  flex-shrink: 0;
  padding: 8px 14px 9px;
  overflow-x: auto;
  border-block: 1px solid var(--kt-border);
  scrollbar-width: thin;
}
.kernel-trace__lanes { position: relative; min-width: 100%; width: max-content; }
.kernel-trace__lane { display: flex; align-items: center; height: 15px; }
.kernel-trace__lane-label {
  position: sticky;
  left: -14px;
  z-index: 1;
  display: inline-flex;
  flex: 0 0 52px;
  align-items: center;
  gap: 5px;
  color: var(--text-muted);
  font-size: 10px;
  background: var(--bg-app, #1e2127);
}
.kernel-trace__lane-label > i { width: 5px; height: 5px; border-radius: 1.5px; background: var(--kt-lane); }
.kernel-trace__marks { display: grid; flex: 1 1 auto; align-items: center; min-width: 0; gap: 2px; }
.kernel-trace__mark {
  height: 9px;
  min-width: 4px;
  padding: 0;
  border: 1px solid transparent;
  border-radius: 2px;
  background: var(--kt-lane);
  opacity: .8;
  cursor: pointer;
  transition: opacity 120ms ease, transform 120ms ease;
}
.kernel-trace__mark:hover { opacity: 1; transform: scaleY(1.35); }
.kernel-trace__mark.is-selected { opacity: 1; box-shadow: 0 0 0 1px var(--text-primary); }
.kernel-trace__mark.tone-failed, .kernel-trace__mark.tone-unknown { background: var(--danger, #df7777); }
.kernel-trace__mark.tone-running { border-color: var(--kt-lane); background: transparent; }
.kernel-trace__mark.tone-pending { border: 1px dashed var(--kt-lane); background: transparent; }
.kernel-trace__cursor {
  position: absolute;
  top: -2px;
  bottom: -2px;
  left: calc(52px + (100% - 52px) * var(--kt-cursor-num, 0));
  z-index: 2;
  width: 1px;
  background: color-mix(in srgb, var(--text-primary) 70%, transparent);
  pointer-events: none;
}

/* 说明：单行截断，悬停看全文 */
.kernel-trace__note {
  display: flex;
  align-items: center;
  gap: 5px;
  margin: 7px 14px;
  color: var(--text-muted);
  font-size: 10px;
  line-height: 1.5;
}
.kernel-trace__note > span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.kernel-trace__note .el-icon { flex: 0 0 auto; font-size: 11px; opacity: .75; }
.kernel-trace__detail .kernel-trace__note { display: block; margin: 8px 0 0; overflow-wrap: anywhere; }

/* 分类：图标胶囊（激活态下划线） */
.kernel-trace__filters {
  display: flex;
  flex-shrink: 0;
  gap: 2px;
  padding: 0 10px;
  overflow-x: auto;
  border-bottom: 1px solid var(--kt-border);
  scrollbar-width: none;
}
.kernel-trace__filters::-webkit-scrollbar { display: none; }
.kernel-trace__filters button {
  position: relative;
  display: inline-flex;
  flex: 0 0 auto;
  align-items: center;
  gap: 5px;
  height: 30px;
  padding: 0 7px;
  color: var(--text-secondary);
  border: 0;
  background: transparent;
  cursor: pointer;
  font: inherit;
  font-size: 11px;
  white-space: nowrap;
  transition: color 140ms ease;
}
.kernel-trace__filters button::after {
  content: '';
  position: absolute;
  right: 7px;
  bottom: -1px;
  left: 7px;
  height: 2px;
  border-radius: 2px 2px 0 0;
  background: transparent;
  transition: background 140ms ease;
}
.kernel-trace__filters button:hover { color: var(--text-primary); }
.kernel-trace__filters button.is-active { color: var(--text-primary); font-weight: 600; }
.kernel-trace__filters button.is-active::after { background: var(--primary-color, #7da6df); }
.kernel-trace__filters .el-icon { font-size: 12px; color: var(--text-muted); }
.kernel-trace__filters button.is-active .el-icon { color: var(--primary-color, #7da6df); }

/* 事件列表：左侧时间轴 + 图标方片 + 单行截断 */
.kernel-trace__events { flex: 1; min-height: 0; padding: 2px 8px 14px; overflow-y: auto; scrollbar-width: thin; }
.kernel-trace__event { position: relative; border-radius: 6px; }
.kernel-trace__event summary {
  position: relative;
  display: flex;
  align-items: center;
  gap: 7px;
  min-height: 32px;
  padding: 4px 6px;
  border-radius: 6px;
  cursor: pointer;
  list-style: none;
}
.kernel-trace__event summary::-webkit-details-marker { display: none; }
.kernel-trace__event summary:hover { background: color-mix(in srgb, var(--text-muted) 8%, transparent); }
.kernel-trace__event.is-open > summary { background: color-mix(in srgb, var(--text-muted) 10%, transparent); }
.kernel-trace__rail { position: relative; display: grid; flex: 0 0 9px; place-items: center; align-self: stretch; }
.kernel-trace__rail::before { content: ''; position: absolute; top: -4px; bottom: -4px; left: 4px; width: 1px; background: var(--kt-border); }
.kernel-trace__event:first-child .kernel-trace__rail::before { top: 50%; }
.kernel-trace__event:last-child .kernel-trace__rail::before { bottom: 50%; }
.kernel-trace__dot {
  position: relative;
  width: 5px;
  height: 5px;
  border-radius: 50%;
  background: var(--kt-lane);
  box-shadow: 0 0 0 3px var(--bg-app, #1e2127);
}
.kernel-trace__chip {
  display: grid;
  flex: 0 0 18px;
  width: 18px;
  height: 18px;
  place-items: center;
  color: var(--kt-lane);
  border-radius: 4px;
  background: color-mix(in srgb, var(--kt-lane) 16%, transparent);
}
.kernel-trace__chip .el-icon { font-size: 11px; }
.kernel-trace__ordinal { flex: 0 0 auto; color: var(--text-muted); font: 10px var(--font-mono, monospace); font-variant-numeric: tabular-nums; }
.kernel-trace__event-main { display: flex; flex: 1; align-items: baseline; gap: 7px; min-width: 0; }
.kernel-trace__event-main strong { flex: 0 1 auto; overflow: hidden; font-size: 12px; font-weight: 500; text-overflow: ellipsis; white-space: nowrap; }
.kernel-trace__event-main code { flex: 1 1 0; min-width: 0; overflow: hidden; color: var(--text-muted); font: 10px var(--font-mono, monospace); text-overflow: ellipsis; white-space: nowrap; }
.kernel-trace__event-state { display: flex; flex: 0 0 auto; flex-direction: column; align-items: flex-end; gap: 1px; color: var(--text-secondary); font-size: 10px; line-height: 1.35; }
.kernel-trace__event-state small { color: var(--text-muted); font: 10px var(--font-mono, monospace); font-variant-numeric: tabular-nums; }
.tone-failed .kernel-trace__event-state > span, .tone-unknown .kernel-trace__event-state > span { color: var(--danger, #df7777); }
.tone-failed .kernel-trace__dot, .tone-unknown .kernel-trace__dot { background: var(--danger, #df7777); }
.tone-failed .kernel-trace__chip, .tone-unknown .kernel-trace__chip { color: var(--danger, #df7777); background: color-mix(in srgb, var(--danger, #df7777) 16%, transparent); }
.tone-pending .kernel-trace__event-state > span { color: #cba365; }
.tone-running .kernel-trace__event-state > span { color: var(--primary-color, #7da6df); }
.tone-running .kernel-trace__dot { background: transparent; box-shadow: 0 0 0 1px var(--kt-lane), 0 0 0 3px var(--bg-app, #1e2127); }

/* 展开详情：键值行（标签暗、值亮） */
.kernel-trace__detail { margin: 0 6px 8px 28px; padding: 8px 10px 9px; border: 1px solid var(--kt-border); border-radius: 6px; background: var(--kt-inset); overflow-wrap: anywhere; }
.kernel-trace__rows { display: grid; gap: 5px; margin: 0; }
.kernel-trace__row { display: grid; grid-template-columns: 42px minmax(0, 1fr); gap: 10px; align-items: baseline; }
.kernel-trace__row dt { color: var(--text-muted); font-size: 10px; }
.kernel-trace__row dd { min-width: 0; margin: 0; color: var(--text-primary); font-size: 11px; line-height: 1.6; }
.kernel-trace__row dd.is-mono { font: 10.5px/1.7 var(--font-mono, monospace); }
.kernel-trace__row.is-error dd { color: var(--danger, #df7777); }
.kernel-trace__monitor { display: flex; flex-wrap: wrap; margin: 9px 0 0; border: 1px solid var(--kt-border); border-radius: 5px; }
.kernel-trace__monitor > div { display: grid; flex: 1 1 85px; align-content: start; gap: 4px; padding: 8px 9px; }
.kernel-trace__monitor > div + div { border-left: 1px solid var(--kt-border); }
.kernel-trace__monitor span { color: var(--text-muted); font-size: 10px; }
.kernel-trace__monitor strong { font-size: 11px; font-weight: 500; }
.kernel-trace__monitor small { color: var(--text-secondary); font-size: 10px; line-height: 1.5; }
.kernel-trace__context { display: grid; gap: 2px; margin: 9px 0 0; padding: 6px 9px; border-left: 2px solid #8392bd; color: var(--text-secondary); font-size: 10px; line-height: 1.6; }
.kernel-trace__context strong { font-weight: 500; color: var(--text-primary); }
.kernel-trace__evidence { display: grid; grid-template-columns: minmax(60px, auto) minmax(0, 1fr); gap: 4px 10px; margin: 9px 0 0; padding-top: 8px; border-top: 1px solid var(--kt-border); font: 10px/1.7 var(--font-mono, monospace); }
.kernel-trace__evidence dt { color: var(--text-muted); overflow-wrap: anywhere; }
.kernel-trace__evidence dd { margin: 0; white-space: pre-wrap; }
.kernel-trace__empty { margin: auto 0; padding: 34px 22px; color: var(--text-muted); font-size: 11px; text-align: center; line-height: 1.8; }
.kernel-trace__empty strong { display: block; margin-bottom: 4px; color: var(--text-secondary); font-weight: 500; }
button:focus-visible, summary:focus-visible, input:focus-visible { outline: 2px solid var(--primary-color, #7da6df); outline-offset: 1px; }
.kernel-trace__search input:focus-visible { outline: 0; }
.kernel-trace__only:focus-within { outline: 2px solid var(--primary-color, #7da6df); outline-offset: 1px; }
</style>
