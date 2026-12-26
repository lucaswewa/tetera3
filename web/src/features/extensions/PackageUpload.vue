<script setup lang="ts">
// A package installed by its upload (P2.17), after Tetera's `ExtensionsSection.vue`: a `.tetx`
// chosen, and "Install it", which sends its bytes where the `extensions` Thing's `upload` says
// (`package.ts`), unless it holds more than the upload takes, which is said and not sent. What it
// installed is said, by its extension's name once the packages are read again: for the next
// start, or as it was already. One refused is said in the server's words, which name the guard
// that refused it. While one goes up no other can be chosen, and it may be given up; one going
// up as the section is left is given up. A version of a package installed replaces it at the
// next start.
import { computed, onBeforeUnmount, ref, shallowRef, useId, useTemplateRef } from 'vue'
import { messageOf, useConnectionStore, useProperty, useThingsStore } from '../../api'
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import { EVERY, EXTENSIONS, PACKAGE, type Installed, type Upload } from './extensions'
import {
  guardOf,
  sizeSaid,
  tooLarge,
  uploadPackage,
  type PackageFile,
  type Uploaded,
} from './package'

const connection = useConnectionStore()
const things = useThingsStore()
const uploadRead = useProperty(EXTENSIONS, 'upload', EVERY)
const installedRead = useProperty(EXTENSIONS, 'installed', EVERY)
const input = useTemplateRef<HTMLInputElement>('input')
const inputId = useId()
const hintId = useId()

/** Where packages go, once it is read: none if this microscope takes none. */
const upload = computed(() => {
  const state = uploadRead.state.value
  return state?.known === true ? (state.value as Upload | null) : undefined
})

const chosen = shallowRef<PackageFile>()
const sending = ref(false)
const installed = shallowRef<Uploaded>()
/** Why the last package wasn't installed, and the guard that refused it, if one did. */
const refused = ref<{ readonly words: string; readonly guard: string | undefined }>()

let controller: AbortController | undefined
onBeforeUnmount(() => controller?.abort())

function picked(): void {
  chosen.value = input.value?.files?.[0] ?? undefined
  refused.value = undefined
  installed.value = undefined
}

async function send(): Promise<void> {
  const file = chosen.value
  const at = upload.value
  if (file === undefined || at === undefined || at === null || sending.value) return
  installed.value = undefined
  refused.value = undefined
  if (tooLarge(file, at)) {
    refused.value = {
      words: `${file.name} holds ${sizeSaid(file.size)}: a package may hold ${sizeSaid(at.limit)} at most.`,
      guard: undefined,
    }
    return
  }
  sending.value = true
  const mine = (controller = new AbortController())
  try {
    installed.value = await uploadPackage(connection.client, at, file, { signal: mine.signal })
  } catch (error) {
    if (!mine.signal.aborted) refused.value = { words: messageOf(error), guard: guardOf(error) }
  } finally {
    sending.value = false
    controller = undefined
  }
  // What waits for the next start has changed, if anything was installed.
  await things.thing(EXTENSIONS)?.read()
}

/** What the last package installed, in words, by its extension's name once it is read. */
const installedSaid = computed(() => {
  const one = installed.value
  if (one === undefined) return undefined
  const listed = installedRead.state.value?.value as Installed[] | undefined
  const name = listed?.find((each) => each.id === one.id)?.manifest?.extension.name || one.id
  return one.changed
    ? `${name} ${one.version} is installed, for the next start.`
    : `${name} ${one.version} was installed already: nothing changed.`
})
</script>

<template>
  <section class="part" aria-labelledby="extensions-install">
    <h3 id="extensions-install" class="part-title">Install a package</h3>
    <p v-if="upload === undefined && uploadRead.state.value?.unread !== undefined" class="said">
      Where packages go couldn’t be read: {{ uploadRead.state.value?.unread }}
    </p>
    <p v-else-if="upload === undefined" class="said" role="status">Reading where packages go…</p>
    <p v-else-if="upload === null" class="said">This microscope takes no packages.</p>
    <template v-else>
      <div class="field">
        <label class="label" :for="inputId">A package, a {{ PACKAGE }} file</label>
        <input
          :id="inputId"
          ref="input"
          class="file"
          type="file"
          :accept="PACKAGE"
          :aria-describedby="hintId"
          :disabled="sending"
          data-package
          @change="picked"
        />
        <p :id="hintId" class="hint">
          An extension’s package, of {{ sizeSaid(upload.limit) }} at most. It is installed for the
          next start; another version of one installed replaces it then, enabled or not as it was.
        </p>
      </div>
      <div class="actions">
        <Button
          kind="primary"
          :label="sending ? 'Installing…' : 'Install it'"
          :disabled="chosen === undefined || sending"
          @click="send"
        />
        <Button v-if="sending" label="Give up" @click="controller?.abort()" />
      </div>
      <div class="said-live" aria-live="polite">
        <Notice v-if="installedSaid !== undefined" tone="success" title="Installed">
          <p>{{ installedSaid }}</p>
        </Notice>
      </div>
      <Notice
        v-if="refused !== undefined"
        tone="danger"
        title="The package wasn’t installed"
        live
        :data-guard="refused.guard"
      >
        <p>{{ refused.words }}</p>
      </Notice>
    </template>
  </section>
</template>

<style scoped>
.part {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.said {
  color: var(--text-muted);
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

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
}

.said-live:empty {
  display: none;
}
</style>
