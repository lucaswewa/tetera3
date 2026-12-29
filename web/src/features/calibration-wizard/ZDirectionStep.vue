<script setup lang="ts">
// The stage's z direction (P3.09): no image says which way is up, so the user does. The wizard
// moves z up by 100 µm through the `stage` Thing's `move_relative`, and asks which way the stage
// went; on the simulator, which can't be watched, it says which way its carriage truly went, as
// `simulation.stage_truth` has it. The answer given, z goes back where it was, in the frame it
// moved up in; `z_direction` keeps the answer, with what `axis_inverted.z` must be; and where z
// is turned otherwise, the wizard sets `stage`'s `axis_inverted.z`, on the user's word.
import { computed, ref, watch } from 'vue'
import { useThing } from '../../api'
import Button from '../../ui/Button.vue'
import RunStatus from './RunStatus.vue'
import { useCalibrationStore } from './instrument'
import { findings, formatUm, needed } from './needs'
import type { Seen, ZDirection } from './records'
import { outputOf, summaryOf, useRunner } from './runs'

/** How far z moves up, and back, µm. */
const MOVE_UM = 100

const emit = defineEmits<{ busy: [busy: boolean] }>()
const stage = useThing('stage')
const direction = useThing('z_direction')
const simulation = useThing('simulation')
const store = useCalibrationStore()
const runner = useRunner()
watch(runner.busy, (now) => emit('busy', now))

/** Whether z has moved up, and waits for the user's answer. */
const moved = ref(false)
/** How far the simulator's carriage truly went for the move up, µm, where it says. */
const truly = ref<number>()
const state = computed(() => store.states['z-direction'])

/** Where the simulator's carriage truly is along z, µm: none off the simulator. */
async function truth(): Promise<number | undefined> {
  try {
    const simulated = await simulation.value?.read('simulated')
    if (simulated?.stage !== true) return undefined
    return (await simulation.value?.read('stage_truth'))?.position.z
  } catch {
    return undefined
  }
}

async function moveUp(): Promise<void> {
  truly.value = undefined
  const before = await truth()
  const went = await runner.go('Moving z up', async (step) => {
    await step('Moving z up', (f) =>
      stage.value?.invoke('move_relative', { x: 0, y: 0, z: MOVE_UM }, f),
    )
    return undefined
  })
  if (!went) return
  runner.dismiss()
  const after = await truth()
  if (before !== undefined && after !== undefined) truly.value = after - before
  moved.value = true
}

/** What the simulator says its carriage did, in words. */
const truthWords = computed(() => {
  const by = truly.value
  if (by === undefined) return undefined
  if (Math.abs(by) < 0.5) return 'On the simulator, its carriage didn’t move along z.'
  return `On the simulator, which can’t be watched, its carriage went ${by > 0 ? 'up' : 'down'} by ${formatUm(Math.abs(by))}.`
})

async function answer(seen: Seen): Promise<void> {
  await runner.go('Confirming the z direction', async (step) => {
    await step('Moving z back where it was', (f) =>
      stage.value?.invoke('move_relative', { x: 0, y: 0, z: -MOVE_UM }, f),
    )
    moved.value = false
    const job = await step('Keeping which way it went', (f) =>
      direction.value?.invoke('run', { settings: { seen } }, f),
    )
    const kept = outputOf(job) as ZDirection | undefined
    const inverted = await stage.value?.read('axis_inverted')
    if (kept !== undefined && inverted !== undefined && inverted.z !== kept.inverted) {
      await stage.value?.write('axis_inverted', { ...inverted, z: kept.inverted })
      return kept.inverted
        ? 'z went down for a move up, so the stage’s z is inverted now: a move up goes up.'
        : 'z went down for a move up, so the stage’s z isn’t inverted now: a move up goes up.'
    }
    return summaryOf(job)
  })
  moved.value = false
  await store.refresh()
}
</script>

<template>
  <div class="step">
    <p>
      The stage’s z is its focus. No image says which way is up, so you do: the wizard moves z up by
      {{ formatUm(MOVE_UM) }}, and you say which way the stage went. Then it moves z back.
    </p>
    <p class="said">
      If the objective works close to the slide, focus away from it first, so that the move can’t
      bring them together.
    </p>
    <div v-if="!moved" class="actions">
      <Button
        :kind="needed(state) ? 'primary' : 'outlined'"
        :label="needed(state) ? 'Move z up' : 'Move z up again'"
        :disabled="runner.busy.value"
        @click="moveUp"
      />
    </div>
    <div v-else class="question" role="group" aria-labelledby="z-question">
      <p id="z-question" class="asked">Which way did the stage go?</p>
      <p v-if="truthWords !== undefined" class="said">{{ truthWords }}</p>
      <div class="actions">
        <Button label="Up" :disabled="runner.busy.value" @click="answer('up')" />
        <Button label="Down" :disabled="runner.busy.value" @click="answer('down')" />
      </div>
    </div>
    <RunStatus :runner="runner" label="The z direction" />
    <div v-if="state.need === 'done'" class="found">
      <p>Confirmed:</p>
      <ul>
        <li v-for="line in findings('z-direction', store.records)" :key="line">{{ line }}</li>
      </ul>
    </div>
    <p v-else-if="state.need === 'stale'" class="said">{{ state.why }}</p>
  </div>
</template>

<style scoped src="./step.css"></style>
