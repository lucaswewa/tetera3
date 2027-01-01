<script setup lang="ts">
// The camera (P3.09): `camera_calibration` on an empty, lit view, near focus and still, which
// sets the exposure and runs the white balance, the flat and the empty view's measure itself;
// then `dark`, with the light off, which takes the flat's exposure. It can't see whether the
// view is empty, so the step asks for one, and on the simulator offers to take its specimen
// off. Where the instrument has an `illumination` Thing, the wizard turns its light off for the
// darks, and on again after, whatever came of them; where it has none, it asks the user to.
// What the camera sees is shown small, as microscope's guide showed it. What it did is said in
// sentences, the calibration's summary and then the darks' (P4.12).
import { computed, ref, watch } from 'vue'
import { consume, useConnectionStore, useThing } from '../../api'
import Button from '../../ui/Button.vue'
import { LiveImage } from '../live-image'
import RunStatus from './RunStatus.vue'
import { useCalibrationStore } from './instrument'
import { findings, needed } from './needs'
import { summaryOf, useRunner, type Step } from './runs'
import { sentences } from './wizard'

/** The light's Thing, typed by hand, as the simulated instrument's document has none. */
const LIGHT = 'illumination'

const emit = defineEmits<{ busy: [busy: boolean] }>()
const connection = useConnectionStore()
const calibration = useThing('camera_calibration')
const dark = useThing('dark')
const simulation = useThing('simulation')
const store = useCalibrationStore()
const runner = useRunner()
watch(runner.busy, (now) => emit('busy', now))

const light = computed(() => {
  const td = connection.descriptions?.[LIGHT]
  return td?.actions?.set_led === undefined ? undefined : consume(connection.client, LIGHT, td)
})
const takesDarks = computed(() => dark.value !== undefined)
const state = computed(() => store.states.camera)
/** Whether the camera's own calibration has run in this step: its darks come next. */
const calibrated = ref(false)
/** Whether its darks have been taken since. */
const darksTaken = ref(false)
/** Whether the simulator has its specimen in view, where it says. */
const specimen = ref<boolean>()

async function readSpecimen(): Promise<void> {
  try {
    const simulated = await simulation.value?.read('simulated')
    specimen.value =
      simulated?.camera === true ? await simulation.value?.read('sample_loaded') : undefined
  } catch {
    specimen.value = undefined
  }
}
watch(simulation, () => void readSpecimen(), { immediate: true })

async function takeOff(): Promise<void> {
  await runner.go('Taking the specimen off', async (step) => {
    await step('Taking the specimen off', (f) => simulation.value?.invoke('remove_sample', null, f))
    return undefined
  })
  runner.dismiss()
  await readSpecimen()
}

/** Takes the darks: the light turned off first where the wizard can, and on again after. */
async function darks(step: Step): Promise<string | undefined> {
  const switched = light.value
  if (switched === undefined) {
    return summaryOf(
      await step('Taking the darks', (f) => dark.value?.invoke('run', { settings: {} }, f)),
    )
  }
  const wasOn = (await switched.readProperty<unknown>('led_on')) !== false
  await step('Turning the light off', (f) => switched.invokeAction('set_led', { led_on: false }, f))
  try {
    return summaryOf(
      await step('Taking the darks', (f) => dark.value?.invoke('run', { settings: {} }, f)),
    )
  } finally {
    // Whatever came of the darks, and if they were cancelled: not a step, so it isn't.
    if (wasOn) await switched.run('set_led', { led_on: true }).catch(() => undefined)
  }
}

async function calibrate(): Promise<void> {
  calibrated.value = false
  darksTaken.value = false
  await runner.go('Calibrating the camera', async (step) => {
    const job = await step('Calibrating the camera', (f) =>
      calibration.value?.invoke('run', { settings: {} }, f),
    )
    calibrated.value = true
    const said = summaryOf(job)
    // Without a light to switch, the user turns it off before the darks.
    if (!takesDarks.value || light.value === undefined) return sentences([said])
    const taken = await darks(step)
    darksTaken.value = true
    return sentences([said, taken])
  })
  await store.refresh()
}

async function takeDarks(): Promise<void> {
  if (await runner.go('Taking the darks', async (step) => sentences([await darks(step)]))) {
    darksTaken.value = true
  }
  await store.refresh()
}

/** Whether the darks are to be taken next: the camera's calibration ran, and they didn't. */
const darksNext = computed(() => calibrated.value && takesDarks.value && !darksTaken.value)
</script>

<template>
  <div class="step">
    <p>
      The camera is calibrated on an even, lit view: its exposure is set, and its white balance,
      flat and empty view are measured<template v-if="takesDarks"
        >; then its darks are taken, with the light off</template
      >.
    </p>
    <ul class="needs">
      <li>An empty slide in the light, near focus: no specimen in view, nothing moving.</li>
      <li v-if="takesDarks && light !== undefined">
        The wizard turns the light off for the darks, and on again after.
      </li>
      <li v-else-if="takesDarks">
        For the darks, after it, the light off, or the camera covered, so that no light reaches it.
      </li>
    </ul>
    <div class="view live-image-box">
      <LiveImage label="What the camera sees" :show-rate="false" :flash-on="null" />
    </div>
    <div v-if="darksNext" class="question">
      <p v-if="light === undefined" class="asked">
        Now turn the light off, or cover the camera, so that no light reaches it; then take the
        darks. Turn the light on again after them.
      </p>
      <p v-else class="asked">
        The darks are still to take: the wizard turns the light off for them, and on again after.
      </p>
      <div class="actions">
        <Button
          kind="primary"
          label="Take the darks"
          :disabled="runner.busy.value"
          @click="takeDarks"
        />
      </div>
    </div>
    <div v-else class="actions">
      <Button
        v-if="specimen === true"
        label="Take the specimen off"
        :disabled="runner.busy.value"
        @click="takeOff"
      />
      <Button
        :kind="needed(state) ? 'primary' : 'outlined'"
        :label="needed(state) ? 'Calibrate the camera' : 'Calibrate the camera again'"
        :disabled="runner.busy.value"
        @click="calibrate"
      />
    </div>
    <RunStatus :runner="runner" label="The camera’s calibration" />
    <div v-if="state.need === 'done'" class="found">
      <p>Calibrated:</p>
      <ul>
        <li v-for="line in findings('camera', store.records)" :key="line">{{ line }}</li>
      </ul>
    </div>
    <p v-else-if="state.need === 'stale'" class="said">{{ state.why }}</p>
  </div>
</template>

<style scoped src="./step.css"></style>
