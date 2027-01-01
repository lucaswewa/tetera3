<script setup lang="ts">
// The stage's range (P3.09): `range_of_motion` finds each end of x and y by following the image,
// `recentre` brings the stage to the middle of them, and the zero is set there through the
// `stage` Thing's `set_zero_position`, one run of the three. Each end is said as found; one found
// at the stage's travel or the search's bound is said to be a limit, not the stage's end. What it
// did is said in sentences: the range's summary, then that the zero is set (P4.12).
import { computed, watch } from 'vue'
import { useThing } from '../../api'
import Button from '../../ui/Button.vue'
import RunStatus from './RunStatus.vue'
import { useCalibrationStore } from './instrument'
import { findings, needed } from './needs'
import { summaryOf, useRunner } from './runs'
import { sentences } from './wizard'

const emit = defineEmits<{ busy: [busy: boolean] }>()
const stage = useThing('stage')
const ranges = useThing('range_of_motion')
const recentre = useThing('recentre')
const store = useCalibrationStore()
const runner = useRunner()
watch(runner.busy, (now) => emit('busy', now))

const state = computed(() => store.states.range)
/** Whether the range focuses as it goes: where `autofocus` is served. */
const focuses = computed(() => store.instrument.served.has('autofocus'))

async function measure(): Promise<void> {
  await runner.go('Measuring the range', async (step) => {
    const found = await step('Finding each end of x and y', (f) =>
      ranges.value?.invoke('run', { settings: {} }, f),
    )
    await step('Bringing the stage to the middle', (f) =>
      recentre.value?.invoke('run', { settings: {} }, f),
    )
    await step('Setting the zero there', (f) => stage.value?.invoke('set_zero_position', null, f))
    return sentences([summaryOf(found), 'The zero is set at the middle.'])
  })
  await store.refresh()
}
</script>

<template>
  <div class="step">
    <p>
      The stage travels along x, then y, to each end, following the image as it goes; then it comes
      back to the middle of them, and its zero is set there.
    </p>
    <ul class="needs">
      <li>
        A specimen with detail in view, near focus<template v-if="focuses"
          >, which it focuses as it goes</template
        >.
      </li>
      <li>Room to travel: nothing beside the stage in its way. It takes some minutes.</li>
    </ul>
    <div class="actions">
      <Button
        :kind="needed(state) ? 'primary' : 'outlined'"
        :label="needed(state) ? 'Measure the range' : 'Measure the range again'"
        :disabled="runner.busy.value"
        @click="measure"
      />
    </div>
    <RunStatus :runner="runner" label="The stage’s range" />
    <div v-if="state.need === 'done'" class="found">
      <p>Measured:</p>
      <ul>
        <li v-for="line in findings('range', store.records)" :key="line">{{ line }}</li>
      </ul>
    </div>
    <p v-else-if="state.need === 'stale'" class="said">{{ state.why }}</p>
  </div>
</template>

<style scoped src="./step.css"></style>
