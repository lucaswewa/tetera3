<script setup lang="ts">
// Capture (P1.26), after microscope's CaptureControl.vue: a run of the `capture` workflow as it is
// set (P1.24), the live image flashing as it is pressed. Every capture is kept in the Gallery, so
// once it is taken the tab says so, with its first download; what failed is said instead. A
// microscope that can't capture says so. On one that asks for its token, the download is fetched
// with it (P2.22, ADR-0033), saying meanwhile that it downloads, and one that fails is said as a
// failure. `c` captures too, while the tab is shown (P3.10). While a capture runs, the button
// says so and takes no press, but stays where the focus can be, so that a capture by keyboard
// leaves the focus on it.
import { computed, ref, shallowRef, watch } from 'vue'
import { ApiError, messageOf, useConnectionStore, useDownloads, useThing } from '../../api'
import { useShortcut } from '../../app/shortcuts'
import { flashLiveImages } from '../live-image'
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import { CAPTURE, GALLERY, UNNAMED, capturedOf, datasetOf, type Captured } from './capture'

const connection = useConnectionStore()
const capture = useThing(CAPTURE)
const gallery = useThing(GALLERY)
const described = computed(() => connection.descriptions !== undefined)

const running = ref(false)
const captured = shallowRef<Captured>()
const failure = shallowRef<{ title: string; message: string }>()
const files = useDownloads(connection.client)
watch(files.failure, (error) => {
  if (error !== undefined) {
    failure.value = { title: 'Couldn’t download the capture', message: messageOf(error) }
  }
})

async function take(): Promise<void> {
  const workflow = capture.value
  if (workflow === undefined || running.value) return
  running.value = true
  captured.value = undefined
  failure.value = undefined
  flashLiveImages()
  try {
    const job = await workflow.run('run', { settings: {} })
    const dataset = datasetOf(job)
    captured.value = dataset === undefined ? UNNAMED : await describe(dataset)
  } catch (error) {
    const locked = error instanceof ApiError && error.kind === 'busy'
    failure.value = {
      title: locked ? 'The microscope is busy' : 'Couldn’t capture',
      message: messageOf(error),
    }
  } finally {
    running.value = false
  }
}

/** The heading the `?` dialog lists `c` under. */
const SHORTCUTS_GROUP = 'Capture'

useShortcut({ keys: 'c', description: 'Capture', group: SHORTCUTS_GROUP, run: () => void take() })

/** What the Gallery says of `dataset`: the capture is kept whether or not it can say. */
async function describe(dataset: string): Promise<Captured> {
  try {
    const details = await gallery.value?.run('details', { dataset })
    return details === undefined ? UNNAMED : capturedOf(details, connection.client.root)
  } catch {
    return UNNAMED
  }
}
</script>

<template>
  <div class="capture">
    <Button
      kind="primary"
      :label="running ? 'Capturing…' : 'Capture'"
      :disabled="capture === undefined"
      :aria-disabled="running ? 'true' : undefined"
      @click="take"
    />
    <p v-if="described && capture === undefined" class="said">
      This microscope can’t capture: it has no camera.
    </p>
    <Notice
      v-if="captured"
      tone="success"
      title="Captured"
      live
      dismissible
      @dismiss="captured = undefined"
    >
      <p>{{ captured.name ?? 'The capture' }} is kept in the Gallery.</p>
      <p v-if="captured.download" class="download">
        <a
          :href="captured.download.href"
          download
          @click="files.save($event, captured.download.href)"
          >{{ captured.download.label }}</a
        >
        <span v-if="files.saving.value" class="saving" role="status">Downloading…</span>
      </p>
    </Notice>
    <Notice
      v-if="failure"
      tone="danger"
      :title="failure.title"
      live
      dismissible
      @dismiss="failure = undefined"
    >
      {{ failure.message }}
    </Notice>
  </div>
</template>

<style scoped>
.capture {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
  align-items: flex-start;
}

.capture > :deep(.notice) {
  align-self: stretch;
}

/* Capturing: as a button that is disabled looks, though it keeps the focus. */
.capture .button[aria-disabled='true'],
.capture .button[aria-disabled='true']:hover,
.capture .button[aria-disabled='true']:active {
  border-color: var(--line-hairline);
  background: var(--surface-pane);
  color: var(--text-muted);
  cursor: progress;
}

.said {
  margin: 0;
  color: var(--text-muted);
}

.download {
  margin-block-start: var(--space-1);
}

/* The download fetched with the token, held whole in the browser until it is saved. */
.saving {
  margin-inline-start: var(--space-2);
  color: var(--text-muted);
}
</style>
