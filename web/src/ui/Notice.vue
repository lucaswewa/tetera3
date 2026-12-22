<script setup lang="ts">
// A notice in the page (ADR-0007): a tone, its icon and a stripe in the tone's colour, a title
// and what the slot says. The tone is said too, not only shown. One that comes as something
// happens is `live`: a status, or an alert for a warning or a failure. One the reader may send
// away is `dismissible`, and says so with `dismiss`.
import { computed } from 'vue'
import Icon from './Icon.vue'
import IconButton from './IconButton.vue'

/** A notice's tone: news, a success, a warning, a failure. */
export type Tone = 'info' | 'success' | 'warning' | 'danger'

const props = withDefaults(
  defineProps<{ tone?: Tone; title: string; live?: boolean; dismissible?: boolean }>(),
  { tone: 'info', live: false, dismissible: false },
)
const emit = defineEmits<{ dismiss: [] }>()

const ICON = { info: 'info', success: 'success', warning: 'warning', danger: 'failure' } as const
const SAID = { info: 'Note', success: 'Done', warning: 'Warning', danger: 'Failed' } as const
const role = computed(() =>
  !props.live
    ? undefined
    : props.tone === 'warning' || props.tone === 'danger'
      ? 'alert'
      : 'status',
)
</script>

<template>
  <div class="notice" :class="tone" :role="role">
    <Icon class="mark" :name="ICON[tone]" />
    <div class="words">
      <p class="title">
        <span class="visually-hidden">{{ SAID[tone] }}: </span>{{ title }}
      </p>
      <div v-if="$slots.default" class="text"><slot /></div>
    </div>
    <IconButton
      v-if="dismissible"
      icon="close"
      :label="`Dismiss: ${title}`"
      @click="emit('dismiss')"
    />
  </div>
</template>

<style scoped>
.notice {
  display: flex;
  align-items: flex-start;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-3);
  border: var(--hairline) solid var(--line-hairline);
  border-inline-start: calc(3 * var(--hairline)) solid var(--tone);
  border-radius: var(--radius-control);
  background: var(--surface-raised);
  color: var(--text);
}

.info {
  --tone: var(--accent-text);
}

.success {
  --tone: var(--success);
}

.warning {
  --tone: var(--warning);
}

.danger {
  --tone: var(--danger);
}

.mark {
  color: var(--tone);
}

.words {
  flex: 1;
  min-width: 0;
}

.title {
  font-weight: var(--weight-semibold);
}

.text {
  color: var(--text-muted);
}
</style>
