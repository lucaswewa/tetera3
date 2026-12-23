<script setup lang="ts">
// A Thing's panel (ADR-0011), as the Thing serves it, its `settings_ui` property (P1.09): read
// when it is drawn, when the service describes the Thing again, and when a button of it asks.
// While it is read, it says so. A Thing the service doesn't serve, one that serves no panel, a
// panel that couldn't be read, and one that isn't a panel, are each told in a notice; one that
// couldn't be read can be read again. Ported from microscope's ServerPanel.vue, on P1.10's
// LiveThing in place of its own request.
import { computed, watch } from 'vue'
import { useConnectionStore, useThingsStore } from '../api'
import Button from '../ui/Button.vue'
import Notice from '../ui/Notice.vue'
import PanelView from './PanelView.vue'
import { SETTINGS_UI, readPanel } from './types'

const props = withDefaults(defineProps<{ thing: string; level?: number }>(), { level: 3 })
const connection = useConnectionStore()
const things = useThingsStore()

const live = computed(() => things.thing(props.thing))
const state = computed(() => live.value?.properties[SETTINGS_UI])
const panel = computed(() =>
  state.value?.known === true ? readPanel(state.value.value) : undefined,
)

function read(): void {
  const found = live.value
  if (found?.readable(SETTINGS_UI) === true) void found.read(SETTINGS_UI)
}
watch(() => connection.descriptions?.[props.thing], read, { immediate: true })

const shown = computed(() => {
  const all = connection.descriptions
  if (all === undefined) return 'reading'
  if (all[props.thing] === undefined) return 'missing'
  if (live.value?.readable(SETTINGS_UI) !== true) return 'none'
  if (state.value?.known !== true) return state.value?.unread === undefined ? 'reading' : 'unread'
  return panel.value === undefined ? 'undrawable' : 'panel'
})
</script>

<template>
  <PanelView
    v-if="shown === 'panel' && panel !== undefined"
    :panel="panel"
    :own="thing"
    :level="level"
    @refresh="read"
  />
  <p v-else-if="shown === 'reading'" class="reading" role="status">Reading the panel…</p>
  <Notice v-else-if="shown === 'missing'" tone="warning" :title="`There is no ${thing}`">
    The service doesn’t serve it, so it has no panel to show.
  </Notice>
  <Notice v-else-if="shown === 'none'" :title="`${thing} has no panel`" />
  <Notice v-else-if="shown === 'unread'" tone="danger" :title="`Couldn’t read ${thing}’s panel`">
    <p>{{ state?.unread }}</p>
    <Button class="again" label="Try again" @click="read" />
  </Notice>
  <Notice v-else tone="danger" :title="`${thing}’s panel can’t be drawn`">
    What it serves isn’t a panel this app can read.
  </Notice>
</template>

<style scoped>
.reading {
  color: var(--text-muted);
}

.again {
  margin-top: var(--space-2);
}
</style>
