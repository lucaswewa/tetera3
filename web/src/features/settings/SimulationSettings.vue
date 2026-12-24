<script setup lang="ts">
// Settings, Simulation (P1.28): the simulated instrument, while the service serves the `simulation`
// Thing (P1.25). Its panel, `settings_ui`, drawn by P1.12's renderers: what lies on the slide, the
// camera's noise, and faults on demand, with Clear, and Home the stage, which asks first. Beside it,
// a picture uploaded to lay on the slide, which no panel can do, while the camera is the
// simulator's. Nothing here is kept: the simulated devices' own settings say how they start.
// Homing takes the instrument lock, so what holds it is said while it is held.
import { computed } from 'vue'
import { useConnectionStore, useProperty } from '../../api'
import { ThingPanel } from '../../server-ui'
import BusyNotice from './BusyNotice.vue'
import PictureUpload from './PictureUpload.vue'

/** The simulation's Thing. */
const SIMULATION = 'simulation'

const connection = useConnectionStore()
const served = computed(() => connection.descriptions?.[SIMULATION] !== undefined)
const simulated = useProperty(SIMULATION, 'simulated', 5_000)

/** Whether the camera is the simulator's, so that a picture can lie on its slide. */
const cameraSimulated = computed(() => {
  const state = simulated.state.value
  if (state?.known !== true) return false
  const value = state.value as { camera?: unknown } | null
  return typeof value === 'object' && value !== null && value.camera === true
})
</script>

<template>
  <div class="simulation">
    <p v-if="connection.descriptions === undefined" class="said" role="status">
      Reading what the microscope has…
    </p>
    <p v-else-if="!served" class="said">
      This microscope isn’t simulated: the service serves no simulation.
    </p>
    <template v-else>
      <BusyNotice waits="The stage can’t be homed" />
      <section v-if="cameraSimulated" class="part" aria-labelledby="settings-simulation-picture">
        <h3 id="settings-simulation-picture" class="part-title">A picture on the slide</h3>
        <PictureUpload />
      </section>
      <div class="panel-column"><ThingPanel :thing="SIMULATION" :level="3" /></div>
    </template>
  </div>
</template>

<style scoped>
.simulation {
  display: flex;
  flex-direction: column;
  gap: var(--space-6);
}

.said {
  color: var(--text-muted);
}

/* Its fields as wide as a reader takes in at a glance. */
.panel-column {
  max-inline-size: 32rem;
}

.part {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}
</style>
