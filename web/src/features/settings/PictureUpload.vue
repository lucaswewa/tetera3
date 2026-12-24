<script setup lang="ts">
// A picture to lay on the simulated slide (P1.28): a file chosen, PNG, JPEG or TIFF, and "Lay it on
// the slide", which PUTs its bytes to the upload the `simulation` Thing's description links, with
// `rel` `edit-media` (`upload.ts`). The service lays it on the slide and puts the slide on the
// stage; what it then shows, its name and size, is said, and the panel beside is read again, as
// its own line names the picture. A file the service refuses is said with its words; while one
// goes up, no other can be chosen, and one going up as the tab is left is given up. The
// simulation's panel has no element for a file (P1.25's notes), so this is the tab's own.
import { computed, onBeforeUnmount, ref, shallowRef, useId, useTemplateRef } from 'vue'
import { messageOf, useConnectionStore, useThingsStore } from '../../api'
import { SETTINGS_UI } from '../../server-ui'
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import {
  PICTURE_FILES,
  pictureSaid,
  uploadHref,
  uploadPicture,
  type PictureFile,
  type PictureInfo,
} from './upload'

/** The simulation's Thing. */
const SIMULATION = 'simulation'

const connection = useConnectionStore()
const things = useThingsStore()
const input = useTemplateRef<HTMLInputElement>('input')
const inputId = useId()
const hintId = useId()

const href = computed(() => uploadHref(connection.descriptions?.[SIMULATION]))
const chosen = shallowRef<PictureFile>()
const sending = ref(false)
const laid = shallowRef<PictureInfo>()
const refused = ref<string>()

let controller: AbortController | undefined
onBeforeUnmount(() => controller?.abort())

function picked(): void {
  chosen.value = input.value?.files?.[0] ?? undefined
  refused.value = undefined
  laid.value = undefined
}

async function send(): Promise<void> {
  const file = chosen.value
  const at = href.value
  if (file === undefined || at === undefined || sending.value) return
  sending.value = true
  refused.value = undefined
  laid.value = undefined
  controller = new AbortController()
  try {
    laid.value = await uploadPicture(connection.client, at, file, { signal: controller.signal })
    // The panel names the picture on the slide, and the slide's kind is now a picture's.
    const simulation = things.thing(SIMULATION)
    if (simulation !== undefined) void simulation.read(SETTINGS_UI)
  } catch (error) {
    if (!controller.signal.aborted) refused.value = messageOf(error)
  } finally {
    sending.value = false
  }
}
</script>

<template>
  <div class="upload">
    <p v-if="href === undefined" class="hint">
      This simulation takes no picture: its description links no upload.
    </p>
    <template v-else>
      <div class="field">
        <label class="label" :for="inputId">A picture to lay on the slide</label>
        <input
          :id="inputId"
          ref="input"
          class="file"
          type="file"
          :accept="PICTURE_FILES"
          :aria-describedby="hintId"
          :disabled="sending"
          @change="picked"
        />
        <p :id="hintId" class="hint">
          A PNG, a JPEG or a TIFF. It lies on the slide as the Picture’s settings below lay it, and
          the slide goes on the stage.
        </p>
      </div>
      <div class="actions">
        <Button
          kind="primary"
          :label="sending ? 'Laying it on the slide…' : 'Lay it on the slide'"
          :disabled="chosen === undefined || sending"
          @click="send"
        />
      </div>
      <div class="said" aria-live="polite">
        <Notice v-if="laid !== undefined" tone="success" title="Laid on the slide">
          <p>{{ pictureSaid(laid) }}.</p>
        </Notice>
      </div>
      <Notice v-if="refused !== undefined" tone="danger" title="The picture wasn’t laid" live>
        <p>{{ refused }}</p>
      </Notice>
    </template>
  </div>
</template>

<style scoped>
.upload {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.field {
  display: grid;
  gap: var(--space-1);
  max-inline-size: 30rem;
}

.label {
  font-weight: var(--weight-semibold);
}

.file {
  max-inline-size: 100%;
  font-size: var(--font-size-body);
}

/* The button the browser draws in the field, as an outlined button. */
.file::file-selector-button {
  min-block-size: var(--control-compact);
  margin-inline-end: var(--space-3);
  padding: 0 var(--space-3);
  border: var(--hairline) solid var(--line-field);
  border-radius: var(--radius-control);
  background: var(--surface-field);
  color: var(--accent-text);
  font: inherit;
  cursor: pointer;
}

.file:disabled::file-selector-button {
  color: var(--text-muted);
  cursor: default;
}

.hint {
  color: var(--text-muted);
  font-size: var(--font-size-small);
}

.said:empty {
  display: none;
}
</style>
