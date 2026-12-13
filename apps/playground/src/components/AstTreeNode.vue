<script setup lang="ts">
import { computed, ref, watch } from 'vue'

import {
  getAstBrackets,
  getAstChildren,
  getAstPreview,
  getAstRange,
  getAstTitle,
  getAstValueClass,
  isPathAncestorOrSelf
} from '../ast/astValue.ts'

import type { AstSelection } from '../types/playground.ts'

defineOptions({
  name: 'AstTreeNode'
})

const props = withDefaults(
  defineProps<{
    depth?: number
    name: string
    path: string
    revealPath?: string
    revealVersion?: number
    root?: boolean
    selectedPath?: string
    value: unknown
  }>(),
  {
    depth: 0,
    revealPath: '',
    revealVersion: 0,
    root: false,
    selectedPath: ''
  }
)

const emit = defineEmits<{
  select: [selection: AstSelection]
}>()

const children = computed(() => getAstChildren(props.value, props.path))
const openable = computed(() => children.value.length > 0)
const openManual = ref<boolean>()
const open = computed(() => openable.value && (openManual.value ?? props.root))
const valueCreated = ref(false)
const rowElement = ref<HTMLElement | null>(null)
const range = computed(() => getAstRange(props.value))
const title = computed(() => getAstTitle(props.value))
const preview = computed(() => getAstPreview(props.value))
const valueClass = computed(() => getAstValueClass(props.value))
const brackets = computed(() => getAstBrackets(props.value))
const rowStyle = computed(() => ({ marginLeft: `${props.depth * 24 + 20}px` }))

watch(
  open,
  value => {
    valueCreated.value ||= value
  },
  { immediate: true }
)

watch(
  () => [props.revealPath, props.revealVersion] as const,
  ([revealPath]) => {
    if (openable.value && isPathAncestorOrSelf(props.path, revealPath)) {
      openManual.value = true
    }

    if (props.path === revealPath) {
      rowElement.value?.scrollIntoView({
        behavior: 'smooth',
        block: 'nearest',
        inline: 'nearest'
      })
    }
  },
  { immediate: true, flush: 'post' }
)

function selectNode(): void {
  emit('select', {
    path: props.path,
    range: range.value,
    value: props.value
  })
}

function handleChildSelect(selection: unknown): void {
  emit('select', selection as AstSelection)
}

function toggleOpen(): void {
  if (!openable.value) {
    return
  }

  openManual.value = !open.value
}

function handleKeyClick(event: MouseEvent): void {
  if (!openable.value) {
    return
  }

  event.stopPropagation()
  selectNode()
  toggleOpen()
}

function handleSummaryClick(): void {
  selectNode()
  toggleOpen()
}

function handleKeydown(event: KeyboardEvent): void {
  if (event.key === 'Enter' || event.key === ' ') {
    event.preventDefault()
    selectNode()
  }

  if (event.key === 'ArrowRight' && openable.value) {
    openManual.value = true
  }

  if (event.key === 'ArrowLeft' && openable.value) {
    openManual.value = false
  }
}
</script>

<template>
  <div class="ast-node">
    <div
      ref="rowElement"
      class="ast-node-row"
      :aria-expanded="openable ? String(open) : undefined"
      :class="{
        'has-range': range !== null,
        'is-selected': selectedPath === path
      }"
      :style="rowStyle"
      role="treeitem"
      tabindex="0"
      @click="selectNode"
      @keydown="handleKeydown"
    >
      <button
        v-if="openable"
        type="button"
        class="ast-toggle"
        :class="{ 'is-open': open }"
        :aria-label="`${open ? 'Collapse' : 'Expand'} ${name}`"
        @click.stop="toggleOpen"
      >
        {{ open ? '-' : '+' }}
      </button>

      <button
        v-if="!root"
        type="button"
        class="ast-key"
        :class="{ 'is-openable': openable }"
        @click.stop="handleKeyClick"
      >
        {{ name }}
      </button>
      <span v-if="!root" class="ast-punctuation">:</span>

      <template v-if="openable">
        <span v-if="title && !root" class="ast-title">{{ title }}</span>
        <span class="ast-bracket">{{ brackets[0] }}</span>
        <button v-if="!open" type="button" class="ast-summary" @click.stop="handleSummaryClick">
          {{ preview }}
        </button>
        <span v-if="!open" class="ast-bracket">{{ brackets[1] }}</span>
      </template>

      <template v-else>
        <span class="ast-value" :class="valueClass">{{ preview }}</span>
        <span v-if="!root" class="ast-comma">,</span>
      </template>
    </div>

    <div v-if="openable && open && valueCreated" class="ast-children" role="group">
      <AstTreeNode
        v-for="child in children"
        :key="child.path"
        :depth="depth + 1"
        :name="child.name"
        :path="child.path"
        :reveal-path="revealPath"
        :reveal-version="revealVersion"
        :selected-path="selectedPath"
        :value="child.value"
        @select="handleChildSelect"
      />
      <div class="ast-bracket-row" :style="rowStyle">{{ brackets[1] }}</div>
    </div>
  </div>
</template>

<style scoped>
.ast-node-row {
  position: relative;
  display: flex;
  align-items: baseline;
  width: fit-content;
  min-height: 26px;
  cursor: pointer;
  font-family: var(--mono);
  white-space: nowrap;
}

.ast-node-row:hover,
.ast-node-row:focus-visible {
  outline: none;
}

.ast-node-row.is-selected .ast-key,
.ast-node-row.is-selected .ast-title,
.ast-node-row.is-selected .ast-value,
.ast-node-row.is-selected .ast-summary {
  border-radius: 4px;
  background: var(--tree-selected);
}

.ast-toggle {
  position: absolute;
  top: 0;
  left: -20px;
  display: inline-grid;
  width: 16px;
  height: 26px;
  place-items: center;
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--accent);
  cursor: pointer;
  font: inherit;
  font-weight: 800;
}

.ast-key,
.ast-title,
.ast-value,
.ast-summary,
.ast-punctuation,
.ast-bracket,
.ast-comma,
.ast-bracket-row {
  font-family: var(--mono);
}

.ast-key {
  appearance: none;
  border: 0;
  padding: 0;
  background: transparent;
  color: var(--ast-key);
  font: inherit;
  font-weight: 700;
  line-height: inherit;
}

.ast-title {
  color: var(--ast-title);
  font-weight: 700;
}

.ast-value.is-string {
  color: var(--ast-string);
}

.ast-value.is-number {
  color: var(--ast-number);
}

.ast-value.is-boolean {
  color: var(--ast-boolean);
}

.ast-value.is-null {
  color: var(--muted);
}

.ast-summary {
  border: 0;
  padding: 0;
  background: transparent;
  color: var(--muted);
  font: inherit;
}

.ast-key.is-openable,
.ast-summary {
  cursor: pointer;
}

.ast-key.is-openable:hover,
.ast-summary:hover {
  text-decoration: underline;
  text-underline-offset: 4px;
}

.ast-punctuation,
.ast-bracket,
.ast-comma,
.ast-bracket-row {
  color: var(--muted);
}

.ast-bracket-row {
  min-height: 26px;
}
</style>
