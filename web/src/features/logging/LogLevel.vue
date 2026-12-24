<script setup lang="ts">
// A record's level (P1.21): its word, and for Info, Warning and Error the registry's icon in the
// level's colour beside it, never the colour alone. The icon says nothing to a screen reader: the
// word is there. Debug and Trace keep the icon's room, so the words line up.
import { computed } from 'vue'
import type { IconName } from '../../ui/icons'
import Icon from '../../ui/Icon.vue'
import { LEVEL_WORDS, type Level } from './log'

const props = defineProps<{ level: Level }>()

/** The icon and its colour's token, for the levels that have one. */
const MARKS: Partial<Record<Level, { readonly name: IconName; readonly colour: string }>> = {
  info: { name: 'info', colour: 'var(--text-muted)' },
  warn: { name: 'warning', colour: 'var(--warning)' },
  error: { name: 'failure', colour: 'var(--danger)' },
}

const look = computed(() => MARKS[props.level])
</script>

<template>
  <span class="log-level" :data-level="level">
    <span class="mark" :style="look === undefined ? undefined : { color: look.colour }">
      <Icon v-if="look !== undefined" :name="look.name" />
    </span>
    <span class="word">{{ LEVEL_WORDS[level] }}</span>
  </span>
</template>

<style scoped>
.log-level {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
  font-weight: var(--weight-semibold);
}

.mark {
  display: inline-flex;
  inline-size: var(--icon);
  block-size: var(--icon);
}

[data-level='trace'] .word,
[data-level='debug'] .word {
  color: var(--text-muted);
}
</style>
