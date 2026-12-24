<script setup lang="ts">
// How far a press goes, and which way (P1.26), ported from microscope's NavigationSection.vue: a
// step along each axis, for the D-pad, the keys and, along z, a notch of the wheel; and each
// axis's inversion, for a camera that sees the stage turned or mirrored. Kept in this browser.
import Field from '../../ui/Field.vue'
import NumberField from '../../ui/NumberField.vue'
import Switch from '../../ui/Switch.vue'
import { AXES, STEP_LIMITS, useControlPreferences } from './preferences'

const preferences = useControlPreferences()
</script>

<template>
  <div class="steps">
    <fieldset>
      <legend>Step per press</legend>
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
      <p class="hint">Along z, a notch of the wheel over the image goes as far.</p>
    </fieldset>
    <fieldset>
      <legend>Move the other way</legend>
      <div class="axes">
        <Field v-for="axis in AXES" :key="axis" :label="axis">
          <Switch v-model="preferences.invert[axis]" />
        </Field>
      </div>
      <p class="hint">For a camera that sees the stage turned or mirrored.</p>
    </fieldset>
  </div>
</template>

<style scoped>
.steps {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

fieldset {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  margin: 0;
  padding: 0;
  border: 0;
  min-inline-size: 0;
}

legend {
  padding: 0;
  margin-block-end: var(--space-2);
  font-weight: var(--weight-semibold);
}

.axes {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: var(--space-2);
}

.hint {
  margin: 0;
  color: var(--text-muted);
  font-size: var(--font-size-small);
}
</style>
