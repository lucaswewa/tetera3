<script setup lang="ts">
// Settings, Stage (P1.28), after microscope's `web/src/settings/StageSettings.vue`: the stage's own
// settings, which the microscope keeps for everyone. Which way each of its axes counts, the frame's
// `axis_inverted` (P1.17), which turns its positions and moves for every client and workflow; and
// the settings its provider describes, its panel, `settings_ui`, which are read when the server
// starts. This browser's own steps and the way its presses go are Stage control's.
import { computed, ref, useId } from 'vue'
import { useConnectionStore, useProperty, useThingsStore } from '../../api'
import { ThingPanel } from '../../server-ui'
import Button from '../../ui/Button.vue'
import Field from '../../ui/Field.vue'
import Notice from '../../ui/Notice.vue'
import Switch from '../../ui/Switch.vue'
import { StageMeasurements } from '../calibrations'
import { AXES, type Axis } from '../control'

/** The stage's Thing. */
const STAGE = 'stage'

/** The frame's inversions, as the stage serves them. */
const INVERTED = 'axis_inverted'

/** Which way each axis counts, as `axis_inverted` says. */
type Inverted = Record<Axis, boolean>

const connection = useConnectionStore()
const things = useThingsStore()
const inverted = useProperty(STAGE, INVERTED)
const served = computed(() => connection.descriptions?.[STAGE] !== undefined)
const refusalId = useId()

function readAgain(): void {
  void things.thing(STAGE)?.read(INVERTED)
}

const shown = computed<Inverted | undefined>(() => {
  const state = inverted.state.value
  if (state?.known !== true) return undefined
  const value = state.value as Partial<Inverted> | null
  if (typeof value !== 'object' || value === null) return undefined
  return { x: value.x === true, y: value.y === true, z: value.z === true }
})
const refusal = computed(() => inverted.state.value?.refusal)
const unread = computed(() =>
  inverted.state.value?.known === true ? undefined : inverted.state.value?.unread,
)
const writing = ref(false)

async function turn(axis: Axis, on: boolean): Promise<void> {
  const now = shown.value
  if (now === undefined) return
  writing.value = true
  try {
    await inverted.write({ ...now, [axis]: on })
  } finally {
    writing.value = false
  }
}
</script>

<template>
  <div class="stage">
    <p v-if="connection.descriptions === undefined" class="said" role="status">
      Reading what the microscope has…
    </p>
    <p v-else-if="!served" class="said">This microscope has no stage.</p>
    <template v-else>
      <section class="part" aria-labelledby="settings-stage-axes">
        <h3 id="settings-stage-axes" class="part-title">Which way its axes count</h3>
        <p>
          An axis counted the other way turns its positions and moves for everyone: the Control tab,
          every window and the workflows. The stage itself is unchanged.
        </p>
        <fieldset
          class="axes-set"
          :aria-describedby="refusal === undefined ? undefined : refusalId"
        >
          <legend class="legend">Counted the other way</legend>
          <div class="axes">
            <Field v-for="axis in AXES" :key="axis" :label="axis">
              <Switch
                :model-value="shown?.[axis] ?? false"
                :disabled="shown === undefined || writing"
                @update:model-value="(on: boolean) => turn(axis, on)"
              />
            </Field>
          </div>
        </fieldset>
        <p v-if="refusal !== undefined" :id="refusalId" class="error" role="alert">
          The stage refused it: {{ refusal }}
        </p>
        <Notice
          v-if="unread !== undefined"
          tone="danger"
          title="Couldn’t read which way they count"
        >
          <p>{{ unread }}</p>
          <Button class="again" label="Try again" @click="readAgain" />
        </Notice>
        <p v-else-if="shown === undefined" class="hint" role="status">
          Reading which way they count…
        </p>
      </section>
      <section class="part" aria-labelledby="settings-stage-own">
        <h3 id="settings-stage-own" class="part-title">Its own settings</h3>
        <p>
          As the stage describes them. They are read when the server starts, so a change takes
          effect from its next start.
        </p>
        <div class="panel-column"><ThingPanel :thing="STAGE" :level="4" /></div>
      </section>
      <StageMeasurements />
    </template>
  </div>
</template>

<style scoped>
.stage {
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

.part p {
  max-inline-size: 40rem;
}

.axes-set {
  margin: 0;
  padding: 0;
  border: none;
  min-inline-size: 0;
}

.legend {
  margin-block-end: var(--space-2);
  padding: 0;
  font-weight: var(--weight-semibold);
}

.axes {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 9rem));
  gap: var(--space-3);
}

.hint {
  color: var(--text-muted);
  font-size: var(--font-size-small);
}

.error {
  color: var(--danger);
  font-size: var(--font-size-small);
}

.again {
  margin-block-start: var(--space-2);
}
</style>
