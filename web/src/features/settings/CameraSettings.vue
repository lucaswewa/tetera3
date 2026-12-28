<script setup lang="ts">
// Settings, Camera (P1.28), after microscope's `web/src/settings/CameraSettings.vue`: a small live
// image, to see what a change does, and the camera's settings as the camera describes them, its
// panel `manual_camera_settings` (P1.17), drawn by P1.12's renderers. The panel's first group is
// the exposure, the gain and the mode, which are set at once; then its provider's settings, which
// it says are read when the server starts. It is read when it is drawn, when the service describes
// the camera again, and each time the camera says it was configured, as a mode changes its ranges,
// or that a vendor feature was set, as one can change what the camera can do (ADR-0038).
// While another holds the microscope, its writes are refused as busy: what holds it is said above.
// The small image is P1.20's live image, so it is off where Display turned the live image off.
import { computed, watch } from 'vue'
import { useConnectionStore, useThingsStore } from '../../api'
import { PanelView, readPanel } from '../../server-ui'
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import { CameraCalibration } from '../calibrations'
import { LiveImage } from '../live-image'
import BusyNotice from './BusyNotice.vue'

/** The camera's Thing. */
const CAMERA = 'camera'

/** The panel the camera serves of its settings. */
const MANUAL = 'manual_camera_settings'

/** The event the camera tells as its configuration changes, which may change its panel. */
const CONFIGURED = 'configured'

/** The event the camera tells as a vendor feature is set, which may change its panel too. */
const FEATURE_SET = 'feature_set'

const connection = useConnectionStore()
const things = useThingsStore()
const live = computed(() => things.thing(CAMERA))
const state = computed(() => live.value?.properties[MANUAL])
const panel = computed(() =>
  state.value?.known === true ? readPanel(state.value.value) : undefined,
)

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
  return panel.value === undefined ? 'undrawable' : 'panel'
})
</script>

<template>
  <div class="camera">
    <p v-if="shown === 'missing'" class="said">This microscope has no camera.</p>
    <template v-else>
      <div class="image">
        <LiveImage label="The live image, small" :show-rate="false" />
      </div>
      <BusyNotice waits="The camera’s settings that apply at once can’t be changed" />
      <div v-if="shown === 'panel' && panel !== undefined" class="panel-column">
        <PanelView :panel="panel" :own="CAMERA" />
      </div>
      <p v-else-if="shown === 'reading'" class="said" role="status">
        Reading the camera’s settings…
      </p>
      <p v-else-if="shown === 'none'" class="said">The camera has no settings to show.</p>
      <Notice
        v-else-if="shown === 'unread'"
        tone="danger"
        title="Couldn’t read the camera’s settings"
      >
        <p>{{ state?.unread }}</p>
        <Button class="again" label="Try again" @click="read" />
      </Notice>
      <Notice v-else tone="danger" title="The camera’s settings can’t be drawn">
        What the camera serves isn’t a panel this app can read.
      </Notice>
      <CameraCalibration />
    </template>
  </div>
</template>

<style scoped>
.camera {
  display: flex;
  flex-direction: column;
  gap: var(--space-6);
}

.image {
  inline-size: 100%;
  max-inline-size: 24rem;
  aspect-ratio: 4 / 3;
  overflow: hidden;
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-control);
}

/* Its fields as wide as a reader takes in at a glance. */
.panel-column {
  max-inline-size: 32rem;
}

.said {
  color: var(--text-muted);
}

.again {
  margin-block-start: var(--space-2);
}
</style>
