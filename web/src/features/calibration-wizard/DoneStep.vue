<script setup lang="ts">
// The wizard's last step (P3.09): each calibration it was asked for, where it stands now, from
// its record, read again as the step opens, and what it found; and where to find them again.
import { onMounted } from 'vue'
import { useCalibrationStore } from './instrument'
import { TASK_NAMES, findings, needed } from './needs'
import type { WizardTask } from './wizard'

defineProps<{ tasks: readonly WizardTask[] }>()
const store = useCalibrationStore()

/** Where `task`'s calibration stands, in a line: what it found follows where it is made. */
function stateLine(task: WizardTask): string {
  const state = store.states[task]
  if (needed(state)) return `Not calibrated: ${state.why}`
  if (state.need !== 'done') return state.why
  return findings(task, store.records).length > 0 ? 'Calibrated:' : 'Calibrated.'
}

onMounted(() => void store.refresh())
</script>

<template>
  <div class="done">
    <ul class="calibrations">
      <li v-for="task in tasks" :key="task" class="calibration">
        <h3 class="name">{{ TASK_NAMES[task] }}</h3>
        <p class="state">{{ stateLine(task) }}</p>
        <ul v-if="store.states[task].need === 'done'" class="found">
          <li v-for="line in findings(task, store.records)" :key="line">{{ line }}</li>
        </ul>
      </li>
    </ul>
    <p class="said">
      Settings › Calibration shows each calibration, and opens the wizard again.
      <template v-if="store.read !== undefined && tasks.some((t) => needed(store.states[t]))">
        What isn’t calibrated waits until the microscope next starts.
      </template>
    </p>
    <p v-if="store.unread !== undefined" class="said" role="status">
      The records couldn’t be read again: {{ store.unread }}
    </p>
  </div>
</template>

<style scoped>
.done {
  display: grid;
  gap: var(--space-3);
}

.calibrations {
  display: grid;
  gap: var(--space-3);
  padding: 0;
  list-style: none;
}

.name {
  margin: 0;
  font-size: var(--font-size-body);
  font-weight: var(--weight-semibold);
}

.found {
  padding-inline-start: var(--space-6);
  font-size: var(--font-size-small);
}

.found:empty {
  display: none;
}

.said {
  color: var(--text-muted);
  font-size: var(--font-size-small);
}
</style>
