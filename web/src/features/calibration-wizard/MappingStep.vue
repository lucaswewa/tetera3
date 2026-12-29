<script setup lang="ts">
// Camera to stage (P3.09): `camera_stage_mapping` makes small moves of the stage and follows the
// image's shift, on a specimen in focus. On the simulator, the step offers to put its specimen
// back, as the camera's step took it off; it focuses by `autofocus`, by its button or by `a`, as
// Control's `a` does (P3.10), or by hand. Its record's geometry is shown once it is made, with
// the moves it left out, and why.
import { computed, onBeforeUnmount, onMounted, ref, useTemplateRef, watch } from 'vue'
import { useThing } from '../../api'
import Button from '../../ui/Button.vue'
import { LiveImage } from '../live-image'
import RunStatus from './RunStatus.vue'
import { useCalibrationStore } from './instrument'
import { findings, needed } from './needs'
import { summaryOf, useRunner } from './runs'

const emit = defineEmits<{ busy: [busy: boolean] }>()
const mapping = useThing('camera_stage_mapping')
const autofocus = useThing('autofocus')
const simulation = useThing('simulation')
const store = useCalibrationStore()
const runner = useRunner()
watch(runner.busy, (now) => emit('busy', now))
const root = useTemplateRef<HTMLElement>('root')

const state = computed(() => store.states.mapping)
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

async function putBack(): Promise<void> {
  await runner.go('Putting the specimen back', async (step) => {
    await step('Putting the specimen back', (f) => simulation.value?.invoke('load_sample', null, f))
    return undefined
  })
  runner.dismiss()
  await readSpecimen()
}

async function focus(): Promise<void> {
  if (autofocus.value === undefined || runner.busy.value) return
  await runner.go('Autofocus', async (step) =>
    summaryOf(await step('Focusing', (f) => autofocus.value?.invoke('run', { settings: {} }, f))),
  )
}

async function map(): Promise<void> {
  await runner.go('Mapping the camera to the stage', async (step) =>
    summaryOf(
      await step('Moving the stage, and following the image', (f) =>
        mapping.value?.invoke('run', { settings: {} }, f),
      ),
    ),
  )
  await store.refresh()
}

/** Whether `target` takes typing: a field, or what is edited. */
function typesIn(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false
  return target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName)
}

/** `a` in the wizard, not in a field, focuses: the shell's shortcuts wait while it is open. */
function pressed(event: KeyboardEvent): void {
  if (event.key !== 'a' || event.repeat || event.defaultPrevented) return
  if (event.ctrlKey || event.altKey || event.metaKey || typesIn(event.target)) return
  const dialog = root.value?.closest('[role="dialog"]')
  if (dialog == null || !(event.target instanceof Node) || !dialog.contains(event.target)) return
  event.preventDefault()
  void focus()
}
onMounted(() => window.addEventListener('keydown', pressed))
onBeforeUnmount(() => window.removeEventListener('keydown', pressed))
</script>

<template>
  <div ref="root" class="step">
    <p>
      The stage makes small moves along x and y, and the image’s shift says how far a pixel is on
      the stage, and which way the image is turned.
    </p>
    <ul class="needs">
      <li>A specimen with detail on the stage, in focus: by Autofocus, or a, or by hand.</li>
      <li>Nothing moving while it runs. It takes a minute or two.</li>
    </ul>
    <div class="view live-image-box">
      <LiveImage label="What the camera sees" :show-rate="false" :flash-on="null" />
    </div>
    <div class="actions">
      <Button
        v-if="specimen === false"
        label="Put the specimen back"
        :disabled="runner.busy.value"
        @click="putBack"
      />
      <Button
        v-if="autofocus !== undefined"
        label="Autofocus"
        aria-keyshortcuts="a"
        :disabled="runner.busy.value"
        @click="focus"
      />
      <Button
        :kind="needed(state) ? 'primary' : 'outlined'"
        :label="needed(state) ? 'Map the camera to the stage' : 'Map it again'"
        :disabled="runner.busy.value"
        @click="map"
      />
    </div>
    <RunStatus :runner="runner" label="Camera to stage" />
    <div v-if="state.need === 'done'" class="found">
      <p>Mapped:</p>
      <ul>
        <li v-for="line in findings('mapping', store.records)" :key="line">{{ line }}</li>
      </ul>
    </div>
    <p v-else-if="state.need === 'stale'" class="said">{{ state.why }}</p>
  </div>
</template>

<style scoped src="./step.css"></style>
