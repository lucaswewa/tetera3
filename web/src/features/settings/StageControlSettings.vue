<script setup lang="ts">
// Settings, Stage control (P1.28), after microscope's `web/src/control/NavigationSection.vue`, which
// its Settings showed as Stage control: the Control tab's preferences, P1.26's, drawn again from the
// same store, `useControlPreferences`, kept in this browser as `tetera.control`. How far a press of
// the D-pad, an arrow key or Page Up or Down moves the stage along each axis, and a notch of the
// wheel along z; and which axes a press moves the other way. These turn only which way this
// browser's keys and buttons move: the stage's own axes, which count for everyone, are the Stage
// section's.
import { AXES, STEP_LIMITS, useControlPreferences } from '../control'
import Field from '../../ui/Field.vue'
import NumberField from '../../ui/NumberField.vue'
import Switch from '../../ui/Switch.vue'

const preferences = useControlPreferences()
const range = `From ${STEP_LIMITS.min} to ${STEP_LIMITS.max.toLocaleString('en-GB')} µm.`
</script>

<template>
  <div class="stage-control">
    <p class="said">
      How the Control tab moves the stage: its D-pad, the arrow keys, Page Up and Page Down, and the
      wheel over its image.
    </p>
    <fieldset class="axes-set">
      <legend class="legend">Step per press</legend>
      <div class="axes">
        <Field v-for="axis in AXES" :key="axis" :label="axis">
          <NumberField
            v-model="preferences.steps[axis]"
            unit="µm"
            :min="STEP_LIMITS.min"
            :max="STEP_LIMITS.max"
          />
        </Field>
      </div>
      <p class="hint">{{ range }} Along z, a notch of the wheel goes as far.</p>
    </fieldset>
    <fieldset class="axes-set">
      <legend class="legend">A press moves the other way</legend>
      <div class="axes">
        <Field v-for="axis in AXES" :key="axis" :label="axis">
          <Switch v-model="preferences.invert[axis]" />
        </Field>
      </div>
      <p class="hint">
        For a camera that sees the stage turned or mirrored. Only this browser’s presses turn: the
        stage’s own axes are in Stage.
      </p>
    </fieldset>
  </div>
</template>

<style scoped>
.stage-control {
  display: flex;
  flex-direction: column;
  gap: var(--space-6);
  max-inline-size: 36rem;
}

.said {
  max-inline-size: 40rem;
}

.axes-set {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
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
</style>
