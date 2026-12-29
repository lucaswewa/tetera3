<script setup lang="ts">
// A run's progress and its end (P3.09), after P1.12's buttons' progress: while it runs, what it
// is doing and its log's latest line, how far it has got where its log says, and Cancel; once it
// has ended, how, in a notice: done, with what it did; cancelled; refused while the instrument
// was busy, with why; or failed, with why.
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import type { Runner } from './runs'

defineProps<{ runner: Runner; label: string }>()
</script>

<template>
  <div class="run-status">
    <div v-if="runner.busy.value" class="running">
      <progress
        class="bar"
        :aria-label="`${label}: how far it has got`"
        :value="runner.fraction.value"
        max="1"
      />
      <div class="words" role="status">
        <p class="doing">{{ runner.doing.value }}…</p>
        <p v-if="runner.line.value !== undefined" class="line">{{ runner.line.value }}</p>
      </div>
      <Button
        :label="runner.cancelling.value ? 'Cancelling…' : 'Cancel'"
        :disabled="runner.cancelling.value"
        @click="runner.cancel()"
      />
    </div>
    <Notice
      v-else-if="runner.outcome.value !== undefined"
      :tone="runner.outcome.value.tone"
      :title="runner.outcome.value.title"
      live
    >
      <template v-if="runner.outcome.value.text !== undefined" #default>
        {{ runner.outcome.value.text }}
      </template>
    </Notice>
  </div>
</template>

<style scoped>
.run-status:empty {
  display: none;
}

.running {
  display: grid;
  grid-template-columns: 1fr auto;
  align-items: center;
  gap: var(--space-2) var(--space-3);
}

.bar {
  grid-column: 1 / -1;
  inline-size: 100%;
  accent-color: var(--accent-fill);
}

.words {
  min-width: 0;
}

.line {
  overflow-wrap: anywhere;
  color: var(--text-muted);
  font-size: var(--font-size-small);
}
</style>
