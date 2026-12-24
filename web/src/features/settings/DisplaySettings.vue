<script setup lang="ts">
// Settings, Display (P1.28), ported from microscope's `web/src/settings/DisplaySettings.vue`: the
// theme, the accent, and turning the live image off, each kept in this browser by the store that
// already keeps it. The theme and the accent are the look's (`useLook`, ADR-0007), kept as
// `tetera.look`, which `index.html` applies before the first paint, so the rail's switch and this
// tab change the same one. The live image's is P1.20's `streamOff`, kept as `tetera.live-image`,
// which every live image follows: it is this browser's alone, as the camera's own stream is the
// microscope's, which `preview`'s `stop_streaming` would stop for every client.
import { useLiveImagePreferences } from '../live-image'
import { useLook } from '../../theme/store'
import { THEMES, type Theme } from '../../theme/theme'
import Field from '../../ui/Field.vue'
import Select from '../../ui/Select.vue'
import Switch from '../../ui/Switch.vue'
import AccentPicker from './AccentPicker.vue'

const look = useLook()
const live = useLiveImagePreferences()

/** The themes, as the select names them: the computer's own first, as it is the default. */
const THEME_LABELS: Readonly<Record<Theme, string>> = {
  system: 'As the computer is',
  light: 'Light',
  dark: 'Dark',
}
const themes = THEMES.map((value) => ({ value, label: THEME_LABELS[value] }))

function setTheme(value: string): void {
  const chosen = THEMES.find((theme) => theme === value)
  if (chosen !== undefined) look.theme = chosen
}
</script>

<template>
  <div class="display">
    <Field
      label="Theme"
      hint="The switch at the foot of the rail turns it light or dark; here it can follow the computer again."
    >
      <Select :model-value="look.theme" :options="themes" @update:model-value="setTheme" />
    </Field>
    <AccentPicker />
    <Field
      label="Turn the live image off"
      hint="No tab shows it or asks the microscope for it, which spares the network and this computer. The camera goes on for everything else."
    >
      <Switch v-model="live.streamOff" />
    </Field>
  </div>
</template>

<style scoped>
.display {
  display: flex;
  flex-direction: column;
  gap: var(--space-6);
  max-inline-size: 36rem;
}

.display > :deep(.field) {
  max-inline-size: 24rem;
}
</style>
