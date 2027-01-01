<script setup lang="ts">
// How a scan ended (P4.07), after microscope's SlideScanPage.vue: what it came to, in the
// workflow's words, and how its stitching went; its images, its sites and how long it ran; the
// stitched image, which the Gallery's deep-zoom viewer opens at `#/gallery/<dataset>` (P4.09), and
// the scan itself there; its ZIP, fetched with the service's token where it asks for one
// (ADR-0033); its log; and the form again, for another.
import { computed } from 'vue'
import { useClient, useDownloads } from '../../api'
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import type { Details } from '../gallery'
import { toneOf } from './run'
import {
  clock,
  stitchingSaid,
  type EndSaid,
  type Images,
  type LogLine,
  type ScanOutput,
} from './scan'
import ScanLog from './ScanLog.vue'

const props = defineProps<{
  end: EndSaid
  /** The workflow's name. */
  workflow?: string | undefined
  /** Its dataset's ID, if it made one. */
  dataset?: string | undefined
  /** Its stitched image's dataset, if it stitched itself. */
  stitched?: string | undefined
  /** Its dataset, as the Gallery last said it. */
  details?: Details | undefined
  /** What its job says it took, if it is a P4.02 scan that completed. */
  output?: ScanOutput | undefined
  images: Images
  /** How long it ran, s, if that is known. */
  elapsed?: number | undefined
  log: readonly LogLine[]
}>()
const emit = defineEmits<{ again: [] }>()

const client = useClient()
const downloads = useDownloads(client)
const DASH = '–'

const name = computed(() => props.details?.entry.card.name)
const taken = computed(() => {
  const { taken, planned } = props.images
  if (taken === undefined) return DASH
  return planned === undefined ? String(taken) : `${taken} of ${planned}`
})
const sites = computed(() => {
  const output = props.output
  if (output === undefined) return undefined
  const glass = output.glass > 0 ? `, ${output.glass} of them glass` : ''
  return `${output.sites}${glass}`
})
const stitching = computed(() => stitchingSaid(props.output))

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
  <div class="scan-end">
    <Notice :tone="toneOf(end)" :title="end.title">{{ end.text }}</Notice>
    <p v-if="stitching !== undefined" class="stitching" data-stitching>{{ stitching }}</p>
    <dl class="facts">
      <div v-if="workflow !== undefined">
        <dt>Workflow</dt>
        <dd data-fact="workflow">{{ workflow }}</dd>
      </div>
      <div v-if="name !== undefined">
        <dt>Scan</dt>
        <dd data-fact="name">{{ name }}</dd>
      </div>
      <div>
        <dt>Images taken</dt>
        <dd data-fact="taken">{{ taken }}</dd>
      </div>
      <div v-if="sites !== undefined">
        <dt>Sites</dt>
        <dd data-fact="sites">{{ sites }}</dd>
      </div>
      <div>
        <dt>Time run</dt>
        <dd data-fact="ran">{{ elapsed === undefined ? DASH : clock(elapsed) }}</dd>
      </div>
    </dl>
    <ul v-if="dataset !== undefined" class="links">
      <li v-if="stitched !== undefined">
        <a :href="`#/gallery/${stitched}`" data-stitched>Open the stitched image</a>
      </li>
      <li>
        <a :href="`#/gallery/${dataset}`" data-gallery>Open the scan in the Gallery</a>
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
      <Button kind="primary" label="Set up another scan" @click="emit('again')" />
    </div>
    <h3>Its log</h3>
    <ScanLog :log="log" label="The scan’s log" />
  </div>
</template>

<style scoped>
.scan-end {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.stitching {
  margin: 0;
  overflow-wrap: anywhere;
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
