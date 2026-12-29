<script setup lang="ts">
// The wizard's welcome (P3.09), after microscope's first step: what will be calibrated, in its
// order, each with why it is asked for, and what it needs: a specimen for the stage's range and
// for camera to stage, an empty slide for the camera between them.
import { computed } from 'vue'
import { useCalibrationStore } from './instrument'
import { TASK_NAMES } from './needs'
import type { Opener, WizardTask } from './wizard'

const props = defineProps<{ tasks: readonly WizardTask[]; by: Opener }>()
const store = useCalibrationStore()

const lead = computed(() => {
  switch (props.by) {
    case 'itself':
      return 'Before it maps, stitches and corrects what it sees, your microscope needs calibrating. The wizard takes you through each calibration in order:'
    case 'settings':
      return 'The wizard takes you through every calibration again, in order:'
    case 'tab':
      return props.tasks.length === 1
        ? 'This needs a calibration made first:'
        : 'This needs calibrations made first, in order:'
  }
  return ''
})

/** What the tasks asked for need, in the order they need it. */
const needs = computed(() => {
  const has = (task: WizardTask) => props.tasks.includes(task)
  const lines: string[] = []
  if (has('z-direction')) {
    lines.push('Room for the stage to move z up and back, 100 µm, clear of the objective.')
  }
  if (has('range')) {
    lines.push(
      'A specimen with detail in view, near focus, for the stage’s range: the stage travels to each end of x and y.',
    )
  }
  if (has('camera')) {
    lines.push('An empty slide in the light, for the camera; then the light off, for its darks.')
  }
  if (has('mapping')) lines.push('A specimen in focus, for camera to stage.')
  return lines
})
</script>

<template>
  <div class="welcome">
    <p>{{ lead }}</p>
    <ol class="tasks">
      <li v-for="task in tasks" :key="task">
        <span class="name">{{ TASK_NAMES[task] }}</span>
        <span v-if="store.states[task].need !== 'done'" class="why">
          {{ store.states[task].why }}
        </span>
      </li>
    </ol>
    <template v-if="needs.length > 0">
      <p>What it needs:</p>
      <ul class="needs">
        <li v-for="line in needs" :key="line">{{ line }}</li>
      </ul>
    </template>
    <p class="said">
      Each step says what it does before it runs, and its run can be cancelled. Skip puts a step off
      until the microscope next starts.
    </p>
  </div>
</template>

<style scoped>
.welcome {
  display: grid;
  gap: var(--space-3);
}

.tasks,
.needs {
  display: grid;
  gap: var(--space-1);
  padding-inline-start: var(--space-6);
}

.name {
  font-weight: var(--weight-semibold);
}

.why {
  display: block;
  color: var(--text-muted);
  font-size: var(--font-size-small);
}

.said {
  color: var(--text-muted);
  font-size: var(--font-size-small);
}
</style>
