<script setup lang="ts">
// Tabs (ADR-0007), on reka-ui's: a list of tabs named by `label`, the chosen one's value as
// `v-model`, and each tab's panel in the slot named by its value. ← and → move between the tabs
// and choose as they go; Home and End go to the ends; Tab goes on into the panel.
import { TabsContent, TabsList, TabsRoot, TabsTrigger } from 'reka-ui'

/** A tab: its value, its label, and whether it can be chosen. */
export interface Tab {
  readonly value: string
  readonly label: string
  readonly disabled?: boolean
}

defineProps<{ tabs: readonly Tab[]; label: string }>()
const value = defineModel<string>({ required: true })
</script>

<template>
  <TabsRoot v-model="value" class="tabs">
    <TabsList class="list" :aria-label="label">
      <TabsTrigger
        v-for="tab in tabs"
        :key="tab.value"
        class="tab"
        :value="tab.value"
        :disabled="tab.disabled"
      >
        {{ tab.label }}
      </TabsTrigger>
    </TabsList>
    <TabsContent v-for="tab in tabs" :key="tab.value" class="panel" :value="tab.value">
      <slot :name="tab.value" />
    </TabsContent>
  </TabsRoot>
</template>

<style scoped>
.list {
  display: flex;
  gap: var(--space-1);
  border-block-end: var(--hairline) solid var(--line-hairline);
}

.tab {
  min-height: var(--control-compact);
  padding: 0 var(--space-3);
  border: 0;
  border-block-end: var(--focus-width) solid var(--line-clear);
  background: none;
  color: var(--text-muted);
  font: inherit;
  cursor: pointer;
}

.tab:hover:not([data-disabled]) {
  background: var(--surface-hover);
  color: var(--text);
}

.tab[data-state='active'] {
  border-block-end-color: var(--accent-text);
  color: var(--accent-text);
  font-weight: var(--weight-semibold);
}

.tab[data-disabled] {
  cursor: not-allowed;
}

.panel {
  padding-block: var(--space-3);
}
</style>
