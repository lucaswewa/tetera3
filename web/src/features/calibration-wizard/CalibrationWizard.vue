<script setup lang="ts">
// The calibration wizard (P3.09), mounted once in the shell, after microscope's
// CalibrationWizard.vue: a dialog of steps, the welcome, then each task asked for, in order, then
// what was found. Back and Next move between them, but not while a step runs; Next says Skip
// while its task is still to calibrate, and Skip puts the task off until the service next
// starts. Escape, or a press beside it, asks before it closes; closed, the tasks still to
// calibrate are put off too, and the focus goes back to what had it as the wizard opened, as a
// dialog of Settings gives it back to its button (P4.12).
//
// It opens by itself on each contact with the service, unless this browser says `off`: where
// the service serves what the tasks run, with those whose calibration is missing or stale and
// not put off in this start. Settings › Calibration opens it with every task, and another tab
// with those it needs, by `openWizard`.
import { computed, nextTick, ref, watch } from 'vue'
import { useConnectionStore, type Descriptions } from '../../api'
import Button from '../../ui/Button.vue'
import Dialog from '../../ui/Dialog.vue'
import CameraStep from './CameraStep.vue'
import DoneStep from './DoneStep.vue'
import MappingStep from './MappingStep.vue'
import RangeStep from './RangeStep.vue'
import WelcomeStep from './WelcomeStep.vue'
import ZDirectionStep from './ZDirectionStep.vue'
import { useCalibrationStore } from './instrument'
import { RUNS, TASK_NAMES, needed } from './needs'
import {
  TASKS,
  closeWizard,
  openWizard,
  opensByItself,
  putOff,
  putOffNow,
  useAsked,
  useOpener,
  type WizardTask,
} from './wizard'

/** A step of the wizard: its welcome, a task, or what was found. */
type Shown = 'welcome' | WizardTask | 'done'

const connection = useConnectionStore()
const store = useCalibrationStore()
const asked = useAsked()
const opener = useOpener()

/** The tasks asked for that the service serves what they run for. */
const tasks = computed(() =>
  (asked.value?.tasks ?? []).filter((one) => store.states[one].need !== 'unserved'),
)
const steps = computed<readonly Shown[]>(() =>
  asked.value === undefined ? [] : ['welcome', ...tasks.value, 'done'],
)
const at = ref(0)
const shown = computed(() => steps.value[at.value])
const task = computed(() =>
  (TASKS as readonly string[]).includes(shown.value ?? '')
    ? (shown.value as WizardTask)
    : undefined,
)
/** Whether the step shown is running. */
const busy = ref(false)
/** Whether the wizard asks before it closes. */
const asking = ref(false)
const open = computed(() => asked.value !== undefined)

/** Tasks put off in this page, for a service that doesn't say when it started. */
const here = new Set<WizardTask>()

/** The tasks put off in the service's start now. */
function putOffAlready(): WizardTask[] {
  const started = store.started
  return started === undefined ? [...here] : putOffNow(localStorage, started)
}

/** Puts `which` off until the service starts again. */
function putAway(which: readonly WizardTask[]): void {
  if (which.length === 0) return
  const started = store.started
  if (started === undefined) for (const one of which) here.add(one)
  else putOff(localStorage, started, which)
}

watch(
  asked,
  (now) => {
    at.value = 0
    busy.value = false
    asking.value = false
    if (now !== undefined) void store.refresh()
  },
  { flush: 'sync' },
)

// While it is open, what the camera applies is followed: a step's state follows the camera's.
watch(
  open,
  (now, _, onCleanup) => {
    if (now) onCleanup(store.followConfig())
  },
  { immediate: true },
)

// On each contact, the descriptions read anew: whether it opens by itself.
let checked: Descriptions | undefined
watch(
  () => [connection.state, connection.descriptions] as const,
  async ([state, all]) => {
    if (state !== 'connected' || all === undefined || all === checked) return
    checked = all
    if (asked.value !== undefined || !opensByItself(localStorage)) return
    const served = TASKS.filter((one) => RUNS[one].every((thing) => all[thing] !== undefined))
    if (served.length === 0 || !(await store.refresh())) return
    if (asked.value !== undefined || !opensByItself(localStorage)) return
    const off = putOffAlready()
    const needing = served.filter((one) => needed(store.states[one]) && !off.includes(one))
    if (needing.length > 0) openWizard(needing, 'itself')
  },
  { immediate: true },
)

const title = computed(() => {
  const now = shown.value
  if (now === 'welcome') {
    return opener.value === 'itself' ? 'Welcome to your microscope' : 'Calibrate the microscope'
  }
  if (now === 'done') return 'Calibration: what was found'
  return now === undefined ? '' : `Calibration: ${TASK_NAMES[now].toLowerCase()}`
})
const description = computed(() => `Step ${at.value + 1} of ${steps.value.length}.`)

/** Whether the task shown is still to calibrate: its Next is Skip. */
const toCalibrate = computed(() => task.value !== undefined && needed(store.states[task.value]))
const nextLabel = computed(() => {
  if (shown.value === 'welcome') return 'Start'
  if (shown.value === 'done') return 'Finish'
  return toCalibrate.value ? 'Skip' : 'Next'
})

function next(): void {
  if (busy.value) return
  if (shown.value === 'done') {
    void finish()
    return
  }
  if (task.value !== undefined && toCalibrate.value) putAway([task.value])
  at.value += 1
}

function back(): void {
  if (!busy.value && at.value > 0) at.value -= 1
}

/**
 * Closes it: the tasks asked for that are still to calibrate put off. Its question goes first, a
 * render before the wizard, so that each gives the focus back to what had it as it opened: the
 * question to the wizard, then the wizard to its opener. Both in one render, the question's
 * focus scope, still there as the wizard's went, held the focus, and took it away with it.
 */
async function finish(): Promise<void> {
  if (asking.value) {
    asking.value = false
    await nextTick()
  }
  putAway(tasks.value.filter((one) => needed(store.states[one])))
  closeWizard()
}

/** Escape, or a press beside it: it asks first. */
function closing(now: boolean): void {
  if (!now && open.value) asking.value = true
}
</script>

<template>
  <Dialog :open="open" :title="title" :description="description" @update:open="closing">
    <div class="calibration-wizard">
      <ol class="steps" aria-label="The wizard’s steps">
        <li
          v-for="(step, n) in steps"
          :key="step"
          class="mark"
          :class="{ now: n === at, past: n < at }"
          :aria-current="n === at ? 'step' : undefined"
        >
          <span class="visually-hidden">
            {{
              step === 'welcome' ? 'Welcome' : step === 'done' ? 'What was found' : TASK_NAMES[step]
            }}
          </span>
        </li>
      </ol>
      <WelcomeStep v-if="shown === 'welcome' && asked !== undefined" :tasks="tasks" :by="opener" />
      <ZDirectionStep v-else-if="shown === 'z-direction'" @busy="busy = $event" />
      <RangeStep v-else-if="shown === 'range'" @busy="busy = $event" />
      <CameraStep v-else-if="shown === 'camera'" @busy="busy = $event" />
      <MappingStep v-else-if="shown === 'mapping'" @busy="busy = $event" />
      <DoneStep v-else-if="shown === 'done'" :tasks="tasks" />
    </div>
    <template #buttons>
      <Button label="Back" :disabled="busy || at === 0" @click="back" />
      <Button
        :kind="toCalibrate ? 'outlined' : 'primary'"
        :label="nextLabel"
        :disabled="busy"
        @click="next"
      />
    </template>
  </Dialog>
  <Dialog
    v-model:open="asking"
    title="Close the calibration wizard?"
    :description="
      busy
        ? 'Its run is cancelled. What isn’t calibrated waits until the microscope next starts, or until Settings › Calibration opens the wizard again.'
        : 'What isn’t calibrated waits until the microscope next starts, or until Settings › Calibration opens the wizard again.'
    "
  >
    <template #buttons>
      <Button label="Keep calibrating" @click="asking = false" />
      <Button kind="primary" label="Close the wizard" @click="finish" />
    </template>
  </Dialog>
</template>

<style scoped>
.calibration-wizard {
  display: grid;
  gap: var(--space-4);
}

.steps {
  display: flex;
  gap: var(--space-1);
  padding: 0;
  list-style: none;
}

.mark {
  flex: 1;
  block-size: var(--space-1);
  border-radius: var(--radius-round);
  background: var(--line-hairline);
}

.mark.past,
.mark.now {
  background: var(--accent-fill);
}

.mark.now {
  outline: var(--hairline) solid var(--accent-fill);
  outline-offset: var(--hairline);
}
</style>
