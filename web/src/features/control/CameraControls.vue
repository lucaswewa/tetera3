<script setup lang="ts">
// The camera's exposure and gain (P1.26), drawn by P1.12's renderers from the panel the camera
// serves, `manual_camera_settings` (P1.17): its elements bound to those two, with the ranges and
// steps of the camera's mode. The panel is read when it is drawn, when the service describes the
// camera again, and each time the camera says it was configured, as a new mode changes them, or
// that a vendor feature was set, as one can change what the camera can do (ADR-0038). A camera
// the service doesn't serve, a panel that couldn't be read, and one with neither, are said. Each
// number is shown to the camera's step (P3.10, `CameraNumber.vue`).
import { computed, watch } from 'vue'
import { useConnectionStore, useThingsStore } from '../../api'
import { PanelView, keyOf, readPanel } from '../../server-ui'
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import CameraNumber from './CameraNumber.vue'
import { CAMERA, CONFIGURED, DRAWN, FEATURE_SET, MANUAL, drawnToStep, picked } from './camera'

const connection = useConnectionStore()
const things = useThingsStore()
const live = computed(() => things.thing(CAMERA))
const state = computed(() => live.value?.properties[MANUAL])
const panel = computed(() => {
  if (state.value?.known !== true) return undefined
  const read = readPanel(state.value.value)
  return read === undefined ? undefined : { elements: picked(read.elements, CAMERA, DRAWN) }
})

function read(): void {
  const found = live.value
  if (found?.readable(MANUAL) === true) void found.read(MANUAL)
}
watch(() => connection.descriptions?.[CAMERA], read, { immediate: true })
watch(
  live,
  (found, _, onCleanup) => {
    if (found === undefined) return
    const leave = [CONFIGURED, FEATURE_SET].map((event) => found.onEvent(event, read))
    onCleanup(() => leave.forEach((go) => go()))
  },
  { immediate: true },
)

const shown = computed(() => {
  const all = connection.descriptions
  if (all === undefined) return 'reading'
  if (all[CAMERA] === undefined) return 'missing'
  if (live.value?.readable(MANUAL) !== true) return 'none'
  if (state.value?.known !== true) return state.value?.unread === undefined ? 'reading' : 'unread'
  if (panel.value === undefined) return 'undrawable'
  return panel.value.elements.length === 0 ? 'none' : 'panel'
})
</script>

<template>
  <div v-if="shown === 'panel' && panel !== undefined" class="panel">
    <template v-for="(element, n) in panel.elements" :key="keyOf(element, n)">
      <CameraNumber v-if="drawnToStep(element)" :element="element" :own="CAMERA" />
      <PanelView v-else :panel="{ elements: [element] }" :own="CAMERA" />
    </template>
  </div>
  <p v-else-if="shown === 'reading'" class="said" role="status">Reading the camera’s settings…</p>
  <p v-else-if="shown === 'missing'" class="said">This microscope has no camera.</p>
  <p v-else-if="shown === 'none'" class="said">The camera has no exposure or gain to set.</p>
  <Notice v-else-if="shown === 'unread'" tone="danger" title="Couldn’t read the camera’s settings">
    <p>{{ state?.unread }}</p>
    <Button class="again" label="Try again" @click="read" />
  </Notice>
  <Notice v-else tone="danger" title="The camera’s settings can’t be drawn">
    What the camera serves isn’t a panel this app can read.
  </Notice>
</template>

<style scoped>
/* As the panel's own renderer lays a panel out. */
.panel {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
  min-width: 0;
}

.said {
  margin: 0;
  color: var(--text-muted);
}

.again {
  margin-block-start: var(--space-2);
}
</style>
