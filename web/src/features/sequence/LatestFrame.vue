<script setup lang="ts">
// A sequence's newest frame (P4.08), as its preview shows it (P1.19), beside the pane in the live
// image's place: fetched with the service's token where it asks for one (ADR-0033), its point and
// its time in the sequence said under it, and to those who can't see it.
import { computed, ref, watch } from 'vue'
import { messageOf, useImageSource } from '../../api'
import type { FrameItem } from '../gallery'
import { clock } from './sequence'

const props = defineProps<{
  frame: FrameItem
  /** The sequence's name, if it is known. */
  name?: string | undefined
}>()

const failed = ref<string>()
const source = useImageSource(() => props.frame.preview ?? undefined, {
  failed: (error) => (failed.value = messageOf(error)),
})
watch(
  () => props.frame.preview,
  () => (failed.value = undefined),
)

/** Where it stands in the sequence: its point, and when it was taken. */
const caption = computed(() => {
  const point = props.frame.frame.record.place?.point
  if (point === undefined || point === null) return `Frame ${props.frame.frame.index}`
  return `Point ${point.index}, at ${clock(point.elapsed / 1_000)}`
})
const alt = computed(() => `${props.name ?? 'The sequence'}’s newest frame: ${caption.value}`)
</script>

<template>
  <figure class="latest">
    <div class="picture">
      <img v-if="source !== undefined" :src="source" :alt="alt" />
      <p v-else-if="failed !== undefined" class="failed">
        Its newest frame couldn’t be shown: {{ failed }}
      </p>
    </div>
    <figcaption>{{ caption }}</figcaption>
  </figure>
</template>

<style scoped>
.latest {
  display: flex;
  flex-direction: column;
  block-size: 100%;
  margin: 0;
  background: var(--surface-page);
}

.picture {
  display: grid;
  flex: 1;
  place-items: center;
  min-block-size: 0;
  padding: var(--space-3);
}

img {
  max-inline-size: 100%;
  max-block-size: 100%;
  object-fit: contain;
}

.failed {
  color: var(--text-muted);
}

figcaption {
  padding: var(--space-2) var(--space-4);
  border-block-start: var(--hairline) solid var(--line-hairline);
  color: var(--text-muted);
  font-size: var(--font-size-small);
  font-variant-numeric: tabular-nums;
}
</style>
