<script setup lang="ts">
// The component gallery (ADR-0007), at `#/dev/gallery` in development only: every component of
// src/ui in each of its states, in the look chosen at its head. Its screenshots, in both themes,
// are the baselines the end-to-end tests compare (web/e2e/gallery).
import { ref } from 'vue'
import { useLook } from '../theme/store'
import { ACCENTS, THEMES } from '../theme/theme'
import Accordion from '../ui/Accordion.vue'
import AccordionSection from '../ui/AccordionSection.vue'
import Button from '../ui/Button.vue'
import Card from '../ui/Card.vue'
import Dialog from '../ui/Dialog.vue'
import DirectionPad, { type Direction } from '../ui/DirectionPad.vue'
import Field from '../ui/Field.vue'
import IconButton from '../ui/IconButton.vue'
import Notice from '../ui/Notice.vue'
import NumberField from '../ui/NumberField.vue'
import Select from '../ui/Select.vue'
import Slider from '../ui/Slider.vue'
import Switch from '../ui/Switch.vue'
import Tabs from '../ui/Tabs.vue'
import Tooltip from '../ui/Tooltip.vue'

const look = useLook()
const words = (w: string) => w[0]?.toUpperCase() + w.slice(1)
const themes = THEMES.map((value) => ({ value, label: words(value) }))
const accents = ACCENTS.map((value) => ({ value, label: words(value) }))
const objectives = [
  { value: '4', label: '4× objective' },
  { value: '10', label: '10× objective' },
  { value: '40', label: '40× objective', disabled: true },
]

const exposure = ref(20)
const none = ref(NaN)
const step = ref(100)
const objective = ref('10')
const unchosen = ref('')
const on = ref(true)
const off = ref(false)
const gain = ref(4)
const dialog = ref(false)
const tab = ref('camera')
const open = ref(['camera'])
const pressed = ref('nothing yet')
const dismissed = ref(false)

function setTheme(value: string) {
  look.theme = THEMES.find((t) => t === value) ?? 'system'
}

function setAccent(value: string) {
  look.accent = ACCENTS.find((a) => a === value) ?? 'magenta'
}

function moved(direction: Direction) {
  pressed.value = direction
}
</script>

<template>
  <main class="gallery">
    <h1>Component gallery</h1>
    <section class="row" aria-label="The look">
      <Field label="Theme">
        <Select :model-value="look.theme" :options="themes" @update:model-value="setTheme" />
      </Field>
      <Field label="Accent">
        <Select :model-value="look.accent" :options="accents" @update:model-value="setAccent" />
      </Field>
    </section>

    <h2>Buttons</h2>
    <div class="row">
      <Button kind="primary" label="Capture" icon="check" />
      <Button label="Outlined" />
      <Button kind="danger" label="Delete" />
      <Button kind="bare" label="Bare" />
      <Button kind="primary" label="Disabled" disabled />
      <Button label="Disabled" disabled />
      <Button kind="danger" label="Disabled" disabled />
    </div>
    <div class="row">
      <IconButton icon="home" label="Home" />
      <IconButton icon="add" label="Add" kind="outlined" />
      <IconButton icon="check" label="Done" kind="primary" />
      <IconButton icon="close" label="Close" kind="danger" />
      <IconButton icon="remove" label="Remove" disabled />
    </div>

    <h2>Fields with units</h2>
    <div class="grid">
      <Field label="Exposure" hint="From 0.1 to 1000 ms">
        <NumberField v-model="exposure" unit="ms" :min="0.1" :max="1000" />
      </Field>
      <Field label="Invalid" error="At most 1000">
        <NumberField v-model="exposure" unit="ms" invalid />
      </Field>
      <Field label="Not set yet">
        <NumberField v-model="none" unit="µm" placeholder="None" />
      </Field>
      <Field label="Read only">
        <NumberField v-model="exposure" unit="ms" readonly />
      </Field>
      <Field label="Disabled">
        <NumberField v-model="exposure" unit="ms" disabled />
      </Field>
    </div>

    <h2>Number steppers</h2>
    <div class="grid">
      <Field label="Step">
        <NumberField v-model="step" unit="µm" stepper :min="1" :step="10" whole />
      </Field>
      <Field label="At its least">
        <NumberField :model-value="1" unit="µm" stepper :min="1" />
      </Field>
      <Field label="Disabled">
        <NumberField v-model="step" unit="µm" stepper disabled />
      </Field>
    </div>

    <h2>Selects</h2>
    <div class="grid">
      <Field label="Objective"><Select v-model="objective" :options="objectives" /></Field>
      <Field label="Not chosen">
        <Select v-model="unchosen" :options="objectives" placeholder="Choose one" />
      </Field>
      <Field label="Invalid" error="Choose an objective">
        <Select v-model="unchosen" :options="objectives" placeholder="Choose one" />
      </Field>
      <Field label="Read only"><Select v-model="objective" :options="objectives" readonly /></Field>
      <Field label="Disabled"><Select v-model="objective" :options="objectives" disabled /></Field>
    </div>

    <h2>Switches</h2>
    <div class="grid">
      <Field label="On"><Switch v-model="on" /></Field>
      <Field label="Off"><Switch v-model="off" /></Field>
      <Field label="Invalid" error="Needed"><Switch v-model="off" /></Field>
      <Field label="Read only"><Switch v-model="on" readonly /></Field>
      <Field label="Disabled, on"><Switch v-model="on" disabled /></Field>
      <Field label="Disabled, off"><Switch v-model="off" disabled /></Field>
    </div>

    <h2>Sliders</h2>
    <div class="grid">
      <Field label="Gain"><Slider v-model="gain" :max="10" :text="`${gain} dB`" /></Field>
      <Field label="Read only"><Slider v-model="gain" :max="10" readonly /></Field>
      <Field label="Disabled"><Slider v-model="gain" :max="10" disabled /></Field>
    </div>

    <h2>Dialogs</h2>
    <div class="row">
      <Button label="Move home…" @click="dialog = true" />
      <Dialog v-model:open="dialog" title="Move home?" description="The stage moves to 0, 0, 0.">
        <template #buttons>
          <Button label="Cancel" @click="dialog = false" />
          <Button kind="primary" label="Move home" @click="dialog = false" />
        </template>
      </Dialog>
    </div>

    <h2>Notices</h2>
    <div class="stack">
      <Notice title="The camera is simulated">Frames come from the simulator.</Notice>
      <Notice tone="success" title="Captured" />
      <Notice tone="warning" title="The stage is near its limit">0.4 mm left in x.</Notice>
      <Notice tone="danger" title="The camera stopped">It sent no frame for 5 s.</Notice>
      <Notice
        v-if="!dismissed"
        title="This one can be dismissed"
        dismissible
        @dismiss="dismissed = true"
      />
    </div>

    <h2>Tooltips</h2>
    <div class="row">
      <Tooltip text="Takes a picture at full resolution">
        <button class="plain" type="button">Pointed at, or focused</button>
      </Tooltip>
    </div>

    <h2>Tabs</h2>
    <Tabs
      v-model="tab"
      label="Settings"
      :tabs="[
        { value: 'camera', label: 'Camera' },
        { value: 'stage', label: 'Stage' },
        { value: 'wizard', label: 'Wizard', disabled: true },
      ]"
    >
      <template #camera><p>The camera's settings.</p></template>
      <template #stage><p>The stage's settings.</p></template>
    </Tabs>

    <h2>Accordion</h2>
    <Accordion v-model="open">
      <AccordionSection value="camera" title="Camera"><p>Exposure and gain.</p></AccordionSection>
      <AccordionSection value="stage" title="Stage"><p>Steps and speed.</p></AccordionSection>
      <AccordionSection value="light" title="Light" disabled><p>Not fitted.</p></AccordionSection>
    </Accordion>

    <h2>Cards</h2>
    <div class="grid">
      <Card title="Capture 12">
        <p>5472 × 3648, 16 bits</p>
        <template #actions>
          <Button label="Open" />
          <Button kind="danger" label="Delete" />
        </template>
      </Card>
      <Card><p>A card with no title.</p></Card>
    </div>

    <h2>D-pad</h2>
    <div class="row">
      <DirectionPad @press="moved" />
      <DirectionPad label="Move the stage, disabled" disabled />
      <p role="status">Pressed: {{ pressed }}</p>
    </div>
  </main>
</template>

<style scoped>
.gallery {
  display: grid;
  gap: var(--space-3);
  max-width: 64rem;
  padding: var(--space-6);
}

h2 {
  margin-block-start: var(--space-4);
}

.row {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-start;
  gap: var(--space-3);
}

.grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(12rem, 1fr));
  gap: var(--space-3);
}

.stack {
  display: grid;
  gap: var(--space-2);
}

.plain {
  min-height: var(--control);
  padding: 0 var(--space-3);
  border: var(--hairline) solid var(--line-field);
  border-radius: var(--radius-control);
  background: var(--surface-field);
}
</style>
