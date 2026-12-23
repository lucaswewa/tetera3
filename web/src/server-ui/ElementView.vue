<script setup lang="ts">
// One element of a panel (ADR-0011), drawn by its kind while its condition holds, each property
// the condition reads followed. A group's elements are drawn so too, in the group, their
// headings a level down. An element of a kind this app doesn't know is drawn as a short note,
// so that a newer service's panel still shows the rest. A button that changes the panel asks for
// it to be read again (`refresh`). Ported from microscope's ServerInterface.vue.
import { computed } from 'vue'
import ButtonView from './ButtonView.vue'
import GroupView from './GroupView.vue'
import HelpView from './HelpView.vue'
import NumberView from './NumberView.vue'
import ProgressView from './ProgressView.vue'
import SelectView from './SelectView.vue'
import SliderView from './SliderView.vue'
import StreamView from './StreamView.vue'
import TextView from './TextView.vue'
import ToggleView from './ToggleView.vue'
import ValueView from './ValueView.vue'
import { useShows } from './bound'
import { isKnown, keyOf, type Element, type KnownElement } from './types'

const props = withDefaults(defineProps<{ element: Element; own: string; level?: number }>(), {
  level: 3,
})
const emit = defineEmits<{ refresh: [] }>()
const shows = useShows(props.element.when, props.own)
const known = computed((): KnownElement | undefined =>
  isKnown(props.element) ? props.element : undefined,
)
</script>

<template>
  <div v-if="shows" class="element" :data-kind="element.kind">
    <GroupView v-if="known?.kind === 'group'" :element="known" :level="level">
      <ElementView
        v-for="(child, n) in known.elements"
        :key="keyOf(child, n)"
        :element="child"
        :own="own"
        :level="known.title ? level + 1 : level"
        @refresh="emit('refresh')"
      />
    </GroupView>
    <NumberView
      v-else-if="known?.kind === 'number' || known?.kind === 'integer'"
      :element="known"
      :own="own"
    />
    <TextView v-else-if="known?.kind === 'text'" :element="known" :own="own" />
    <ToggleView v-else-if="known?.kind === 'toggle'" :element="known" :own="own" />
    <SelectView v-else-if="known?.kind === 'select'" :element="known" :own="own" />
    <SliderView v-else-if="known?.kind === 'slider'" :element="known" :own="own" />
    <ButtonView
      v-else-if="known?.kind === 'button'"
      :element="known"
      :own="own"
      @refresh="emit('refresh')"
    />
    <ProgressView v-else-if="known?.kind === 'progress'" :element="known" :own="own" />
    <ValueView v-else-if="known?.kind === 'value'" :element="known" :own="own" />
    <HelpView v-else-if="known?.kind === 'help'" :element="known" />
    <StreamView v-else-if="known?.kind === 'stream'" :camera="known.camera" :label="known.label" />
    <p v-else class="unknown-kind">
      This part of the panel, a “{{ element.kind }}”, needs a newer version of the app.
    </p>
  </div>
</template>

<style scoped>
.element {
  min-width: 0;
}

.unknown-kind {
  color: var(--text-muted);
  font-size: var(--font-size-small);
}
</style>
