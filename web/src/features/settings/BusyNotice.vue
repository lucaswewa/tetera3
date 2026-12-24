<script setup lang="ts">
// Who holds the microscope (P1.28): while a job or an action holds the instrument lock, what it is,
// as P1.21's status says it, read once a second for the whole app; and what waits until it ends.
// A write the lock refuses is a 409 that doesn't say who holds it (P1.17's notes), so a field that
// shows the refusal is told why here. Nothing while the lock is free, or the status unknown.
import { computed } from 'vue'
import Notice from '../../ui/Notice.vue'
import { useInstrumentStatus } from '../status'

const props = defineProps<{
  /** What waits while it is held, a sentence without its stop: "The stage can’t be homed". */
  waits: string
}>()

const status = useInstrumentStatus()

/** What holds the lock, while the status is known and says one does. */
const holder = computed(() => {
  if (status.level === 'unknown') return undefined
  return status.status?.lock.holder?.claim ?? undefined
})
const waiting = computed(() => (status.status?.lock.waiting ?? []).length)
const said = computed(() => {
  const more =
    waiting.value === 0
      ? ''
      : waiting.value === 1
        ? ' One more waits.'
        : ` ${waiting.value} more wait.`
  return `${props.waits} until it ends.${more}`
})
</script>

<template>
  <div class="busy" aria-live="polite">
    <Notice
      v-if="holder !== undefined"
      tone="warning"
      :title="`The microscope is busy: ${holder.title}`"
    >
      <p>{{ said }}</p>
    </Notice>
  </div>
</template>

<style scoped>
.busy:empty {
  display: none;
}
</style>
