<script setup lang="ts">
// How a sequence ended (P4.08), after microscope's SequencePage.vue: what it came to, in the
// workflow's words; its points taken and skipped, and how long it ran; the sequence in the
// Gallery, whose viewer opens it at `#/gallery/<dataset>` (P4.09), and its ZIP, fetched with the
// service's token where it asks for one (ADR-0033); its log; and the form again, for another.
import { computed } from 'vue'
import { useClient, useDownloads } from '../../api'
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import type { Details } from '../gallery'
import { toneOf } from './run'
import SequenceLog from './SequenceLog.vue'
import { clock, type EndSaid, type LogLine, type Standing } from './sequence'

const props = defineProps<{
  end: EndSaid
  /** Its dataset's ID, if it made one. */
  dataset?: string | undefined
  /** Its dataset, as the Gallery last said it. */
  details?: Details | undefined
  standing: Standing
  /** How long it ran, s, if that is known. */
  ran?: number | undefined
  log: readonly LogLine[]
}>()
const emit = defineEmits<{ again: [] }>()

const client = useClient()
const downloads = useDownloads(client)
const DASH = '–'

const name = computed(() => props.details?.entry.card.name)
const taken = computed(() => {
  const frames = props.details?.entry.frames ?? props.standing.taken
  const points = props.standing.points ?? props.details?.entry.planned ?? undefined
  if (frames === undefined) return DASH
  return points === undefined ? String(frames) : `${frames} of ${points}`
})

/** Its ZIP: the card's download of everything, else the Gallery's route for it (P1.19). */
const zip = computed(() => {
  const entry = props.details?.entry
  if (entry !== undefined) {
    const i = entry.card.downloads.findIndex((one) => one.file.of === 'archive')
    const link = i < 0 ? undefined : entry.links.downloads[i]
    if (link !== undefined) return new URL(link, client.root).href
  }
  return props.dataset === undefined
    ? undefined
    : new URL(`captures/${props.dataset}/zip`, client.root).href
})
</script>

<template>
  <div class="sequence-end">
    <Notice :tone="toneOf(end)" :title="end.title">{{ end.text }}</Notice>
    <dl class="facts">
      <div v-if="name !== undefined">
        <dt>Sequence</dt>
        <dd data-fact="name">{{ name }}</dd>
      </div>
      <div>
        <dt>Points taken</dt>
        <dd data-fact="taken">{{ taken }}</dd>
      </div>
      <div>
        <dt>Points skipped</dt>
        <dd data-fact="skipped">{{ standing.skipped ?? DASH }}</dd>
      </div>
      <div>
        <dt>Time run</dt>
        <dd data-fact="ran">{{ ran === undefined ? DASH : clock(ran) }}</dd>
      </div>
    </dl>
    <ul v-if="dataset !== undefined" class="links">
      <li>
        <a :href="`#/gallery/${dataset}`" data-gallery>Open it in the Gallery</a>
      </li>
      <li v-if="zip !== undefined">
        <a :href="zip" download data-zip @click="downloads.save($event, zip)">Download its ZIP</a>
        <span v-if="downloads.saving.value" class="saving" role="status"> Downloading…</span>
      </li>
    </ul>
    <Notice
      v-if="downloads.failure.value !== undefined"
      tone="danger"
      title="Its ZIP didn’t download"
      live
    >
      {{ downloads.failure.value.message }}
    </Notice>
    <div class="row">
      <Button kind="primary" label="Set up another sequence" @click="emit('again')" />
    </div>
    <h3>Its log</h3>
    <SequenceLog :log="log" label="The sequence’s log" />
  </div>
</template>

<style scoped>
.sequence-end {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.facts {
  display: grid;
  grid-template-columns: max-content 1fr;
  gap: var(--space-1) var(--space-3);
  margin: 0;
}

.facts > div {
  display: contents;
}

dt {
  color: var(--text-muted);
}

dd {
  margin: 0;
  font-variant-numeric: tabular-nums;
  overflow-wrap: anywhere;
}

.links {
  display: grid;
  gap: var(--space-2);
  margin: 0;
  padding: 0;
  list-style: none;
}

.saving {
  color: var(--text-muted);
}

h3 {
  margin: 0;
  font-size: var(--font-size-body);
}
</style>
