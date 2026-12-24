<script setup lang="ts">
// The accent (P1.28), one of P0.03's nine, as microscope's Display chose it: a radio button for
// each, with a swatch of its colour and its colour's name, in three groups, magentas, greens and
// blues. Chosen, it is the look's (`useLook`, kept as `tetera.look`), and the whole app takes it at
// once. The arrow keys go from one to the next, as a radio group's do; the swatch says nothing
// more than the name beside it. Native radio buttons, drawn as P1.27's check boxes are: P0.03 has
// no radio group.
import { useId } from 'vue'
import { useLook } from '../../theme/store'
import { ACCENT_GROUPS, isAccent } from './accents'

const look = useLook()
const name = useId()

function choose(event: Event): void {
  const value = (event.target as HTMLInputElement).value
  if (isAccent(value)) look.accent = value
}
</script>

<template>
  <fieldset class="accent">
    <legend class="legend">Accent</legend>
    <div class="groups">
      <fieldset v-for="group in ACCENT_GROUPS" :key="group.title" class="group">
        <legend class="group-title">{{ group.title }}</legend>
        <label v-for="choice in group.accents" :key="choice.id" class="choice">
          <input
            type="radio"
            :name="name"
            :value="choice.id"
            :checked="look.accent === choice.id"
            @change="choose"
          />
          <span class="swatch" :data-accent="choice.id" aria-hidden="true" />
          <span>{{ choice.label }}</span>
        </label>
      </fieldset>
    </div>
    <p class="hint">Buttons, links, the chosen tab and the focus ring take its colour.</p>
  </fieldset>
</template>

<style scoped>
.accent,
.group {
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

.groups {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(10rem, 1fr));
  gap: var(--space-3) var(--space-6);
}

.group {
  display: grid;
  align-content: start;
  gap: var(--space-1);
}

.group-title {
  margin-block-end: var(--space-1);
  padding: 0;
  color: var(--text-muted);
  font-size: var(--font-size-small);
}

.choice {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-block-size: var(--control-compact);
  cursor: pointer;
}

.choice input {
  flex: none;
  inline-size: var(--checkbox);
  block-size: var(--checkbox);
  margin: 0;
  accent-color: var(--accent-fill);
  cursor: pointer;
}

/* The accent's own fill, as tokens.css gives any element that names one. */
.swatch {
  flex: none;
  inline-size: 1.25rem;
  block-size: 1.25rem;
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-round);
  background: var(--accent-fill);
}

.hint {
  margin-block-start: var(--space-2);
  color: var(--text-muted);
  font-size: var(--font-size-small);
}
</style>
