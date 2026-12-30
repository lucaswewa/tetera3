<script setup lang="ts">
// Settings › Calibration (P3.09), placed in this folder by M3's kickoff: each calibration's state,
// from its record, read as the section is shown, when it was made and what it found, or why it is
// missing or stale; and the wizard opened again with every task the microscope serves. The
// camera's exposure and gain aren't kept across the service's restart: where they differ from
// what its calibration settled on, the section says so, and sets them again on the user's word.
// While it is shown, what the camera applies is followed: the camera's state, and its exposure
// and gain, follow the camera, wherever it is set.
import { computed, onScopeDispose, ref, watch } from 'vue'
import { messageOf, useConnectionStore, useThing } from '../../api'
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import { useCalibrationStore } from './instrument'
import { TASK_NAMES, findings, formatNumber, formatTime, madeAt, type Need } from './needs'
import { TASKS, openWizard, type WizardTask } from './wizard'

const props = withDefaults(defineProps<{ locale?: string; timeZone?: string }>(), {
  locale: undefined,
  timeZone: undefined,
})
const connection = useConnectionStore()
const camera = useThing('camera')
const store = useCalibrationStore()

/** The camera's exposure, ms, and gain now, as it last told what it applied. */
const now = computed(() => {
  const config = store.config
  if (typeof config !== 'object' || config === null) return undefined
  const { exposure, gain } = config as { readonly exposure?: unknown; readonly gain?: unknown }
  if (typeof exposure !== 'number') return undefined
  return { exposure, gain: typeof gain === 'number' ? gain : null }
})
const setting = ref(false)
const failure = ref<string>()

// Read as the section is shown, and again at each contact, the descriptions read anew.
watch(
  () => connection.descriptions,
  (all) => {
    if (all !== undefined) void store.refresh()
  },
  { immediate: true },
)
// Followed once that reading is on its way: it reads what the camera applied with the rest.
onScopeDispose(store.followConfig())

const served = computed(() => TASKS.filter((task) => store.states[task].need !== 'unserved'))

/** Where each calibration stands, in words. */
function stateWords(task: WizardTask): string {
  const state = store.states[task]
  const made = madeAt(task, store.records)
  const at = made === undefined ? '' : ` on ${formatTime(made, props)}`
  const words: Record<Need, string> = {
    done: `Calibrated${at}.`,
    missing: `Not calibrated: ${state.why}`,
    stale: `To calibrate again: ${state.why}`,
    unserved: 'This microscope doesn’t calibrate it.',
  }
  return words[state.need]
}

/** Whether two exposures, ms, are one: to the camera's rounding. */
const sameExposure = (a: number, b: number) => Math.abs(a - b) <= 0.005 * Math.max(a, b)
const sameGain = (a: number | null, b: number | null) =>
  a === null || b === null
    ? a === b
    : Math.abs(a - b) <= 1e-6 * Math.max(Math.abs(a), Math.abs(b), 1)

/** What the camera's calibration settled on, where the camera is now set otherwise. */
const settled = computed(() => {
  const record = store.records.camera
  const camera = now.value
  if (record === undefined || camera === undefined || store.states.camera.need !== 'done') {
    return undefined
  }
  const { exposure, gain } = record.exposure
  if (sameExposure(exposure, camera.exposure) && sameGain(gain, camera.gain)) return undefined
  return { exposure, gain }
})

function exposureWords(exposure: number, gain: number | null): string {
  return gain === null
    ? `${formatNumber(exposure, 2)} ms`
    : `${formatNumber(exposure, 2)} ms at a gain of ${formatNumber(gain, 2)}`
}

async function setAgain(): Promise<void> {
  const thing = camera.value
  const wanted = settled.value
  if (thing === undefined || wanted === undefined || setting.value) return
  setting.value = true
  failure.value = undefined
  try {
    await thing.write('exposure', wanted.exposure)
    if (wanted.gain !== null) await thing.write('gain', wanted.gain)
  } catch (error) {
    failure.value = messageOf(error)
  } finally {
    // What the camera made of them, it tells as it applies them.
    setting.value = false
  }
}
</script>

<template>
  <div class="calibration">
    <p class="about">
      The microscope is calibrated in order: the stage’s z direction and range, the camera, then
      camera to stage. The wizard takes you through each, saying what it needs.
    </p>
    <div class="actions">
      <Button
        kind="primary"
        label="Calibrate…"
        :disabled="served.length === 0"
        @click="openWizard(served, 'settings')"
      />
    </div>
    <p v-if="store.read === undefined && store.unread === undefined" class="said" role="status">
      Reading the calibrations…
    </p>
    <Notice
      v-else-if="store.unread !== undefined"
      tone="warning"
      title="The calibrations couldn’t be read"
    >
      {{ store.unread }}
    </Notice>
    <ul v-if="store.read !== undefined" class="calibrations">
      <li v-for="task in TASKS" :key="task" class="entry" :data-need="store.states[task].need">
        <h3 class="name">{{ TASK_NAMES[task] }}</h3>
        <p class="state">{{ stateWords(task) }}</p>
        <ul v-if="store.states[task].need !== 'unserved'" class="found">
          <li v-for="line in findings(task, store.records)" :key="line">{{ line }}</li>
        </ul>
        <div v-if="task === 'camera' && settled !== undefined" class="settled">
          <p>
            The camera is set to {{ exposureWords(now!.exposure, now!.gain) }} now; its calibration
            settled on {{ exposureWords(settled.exposure, settled.gain) }}.
          </p>
          <Button label="Set them again" :disabled="setting" @click="setAgain" />
        </div>
        <Notice
          v-if="task === 'camera' && failure !== undefined"
          tone="danger"
          title="The camera wasn’t set again"
          live
        >
          {{ failure }}
        </Notice>
      </li>
    </ul>
  </div>
</template>

<style scoped>
.calibration {
  display: grid;
  gap: var(--space-4);
}

.about {
  max-inline-size: 40rem;
}

.actions {
  display: flex;
  gap: var(--space-2);
}

.calibrations {
  display: grid;
  gap: var(--space-4);
  padding: 0;
  list-style: none;
}

.entry {
  display: grid;
  gap: var(--space-1);
  max-inline-size: 40rem;
}

.name {
  margin: 0;
  font-size: var(--font-size-body);
  font-weight: var(--weight-semibold);
}

.state {
  color: var(--text-muted);
}

.found {
  padding-inline-start: var(--space-6);
  font-size: var(--font-size-small);
}

.settled {
  display: grid;
  justify-items: start;
  gap: var(--space-2);
  margin-block-start: var(--space-2);
}

.said {
  color: var(--text-muted);
}
</style>
