<script setup lang="ts">
// Autofocus (P3.10), after microscope's AutofocusControl.vue: a run of the `autofocus` workflow as
// it is set (P3.03), from its button or from `a` while the tab is shown. It sweeps fast while the
// camera streams, as it does here, and steps otherwise (ADR-0042). While it runs, its progress is
// said as its job tells it, and the button stops it: one button, which keeps the focus as it
// changes. Asked while another job holds the instrument, it says which, and doesn't run; asked
// while a move holds it for a moment, outside any job, its run waits its turn (P4.10). Where it
// found the focus is said once it has; a sweep that found nothing to focus on says so, the stage
// back where it started, and a stop asked for isn't a failure.
import { computed, ref, shallowRef } from 'vue'
import { ApiError, messageOf, useConnectionStore, useThing, type Invocation } from '../../api'
import { useShortcut } from '../../app/shortcuts'
import { readStatus } from '../status'
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import type { Tone } from '../../ui/Notice.vue'
import {
  AUTOFOCUS,
  AUTOFOCUS_LABEL,
  focusedSaid,
  heldBy,
  plainly,
  progressOf,
  type AutofocusJob,
} from './autofocus'
import { SHORTCUTS_GROUP } from './useJog'

const connection = useConnectionStore()
const autofocus = useThing(AUTOFOCUS)
const status = useThing('status')
const described = computed(() => connection.descriptions !== undefined)

/** A run asked for, until its invocation has started: then the invocation, until it ends. */
const starting = ref(false)
const running = shallowRef<Invocation<AutofocusJob>>()
const busy = computed(() => starting.value || running.value !== undefined)
/** How far the run has got, as its job last said. */
const progress = ref<string>()
const outcome = shallowRef<{ tone: Tone; title: string; message: string }>()
/** Whether the reader asked for the run to stop: its cancel isn't a failure. */
let stopping = false

/** What holds the instrument now: undefined while it is free, or if the status can't say. */
async function holder(): Promise<string | undefined> {
  try {
    return heldBy(readStatus(await status.value?.read('status')))
  } catch {
    // The run itself is refused if the instrument is taken; the status is only asked first.
    return undefined
  }
}

async function run(): Promise<void> {
  const workflow = autofocus.value
  if (workflow === undefined || busy.value) return
  starting.value = true
  stopping = false
  outcome.value = undefined
  progress.value = undefined
  try {
    const held = await holder()
    if (held !== undefined) {
      outcome.value = {
        tone: 'warning',
        title: 'The microscope is busy',
        message: `${held} holds the instrument: autofocus once it has finished.`,
      }
      return
    }
    if (stopping) return
    const invocation = await workflow.invoke(
      'run',
      { settings: {} },
      { onUpdate: (record) => (progress.value = progressOf(record) ?? progress.value) },
    )
    running.value = invocation
    starting.value = false
    // Stop was pressed as it started.
    if (stopping) void cancel(invocation)
    const job = await invocation.output()
    outcome.value = { tone: 'success', title: 'In focus', message: focusedSaid(job) }
  } catch (error) {
    outcome.value = said(error)
  } finally {
    starting.value = false
    running.value = undefined
    stopping = false
  }
}

/** What a run that didn't end well says. */
function said(error: unknown): { tone: Tone; title: string; message: string } {
  if (error instanceof ApiError && error.kind === 'cancelled' && stopping) {
    return {
      tone: 'info',
      title: 'Autofocus stopped',
      message: 'The stage goes back to where it started.',
    }
  }
  if (error instanceof ApiError && error.kind === 'busy') {
    return { tone: 'warning', title: 'The microscope is busy', message: messageOf(error) }
  }
  if (error instanceof ApiError && error.reason === 'not_found') {
    return {
      tone: 'warning',
      title: 'Nothing to focus on here',
      message: `${plainly(messageOf(error))}. The stage is back where it started.`,
    }
  }
  return { tone: 'danger', title: 'Autofocus failed', message: plainly(messageOf(error)) }
}

/** Stops the run: at once, or as soon as it has started. */
function stop(): void {
  if (!busy.value || stopping) return
  stopping = true
  if (running.value !== undefined) void cancel(running.value)
}

async function cancel(invocation: Invocation): Promise<void> {
  try {
    await invocation.cancel()
  } catch (error) {
    stopping = false
    outcome.value = { tone: 'danger', title: 'Autofocus didn’t stop', message: messageOf(error) }
  }
}

/** Autofocus, or Stop while it runs: one button, which keeps the focus as it changes. */
function runOrStop(): void {
  if (busy.value) stop()
  else void run()
}

useShortcut({
  keys: 'a',
  description: AUTOFOCUS_LABEL,
  group: SHORTCUTS_GROUP,
  run: () => void run(),
})
</script>

<template>
  <div class="autofocus">
    <div class="row">
      <Button
        :kind="busy ? 'danger' : 'outlined'"
        :label="busy ? 'Stop' : AUTOFOCUS_LABEL"
        :disabled="autofocus === undefined"
        @click="runOrStop"
      />
      <!-- Always there, so that nothing moves as a run starts and ends. -->
      <p class="progress" role="status">
        {{ busy ? (progress ?? 'Focusing…') : '' }}
      </p>
    </div>
    <p v-if="described && autofocus === undefined" class="said">
      This microscope can’t autofocus: it has no camera or no stage.
    </p>
    <Notice
      v-if="outcome"
      :tone="outcome.tone"
      :title="outcome.title"
      live
      dismissible
      @dismiss="outcome = undefined"
    >
      {{ outcome.message }}
    </Notice>
  </div>
</template>

<style scoped>
.autofocus {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.row {
  display: flex;
  gap: var(--space-3);
  align-items: center;
}

.progress,
.said {
  margin: 0;
}

.progress {
  flex: 1;
  min-inline-size: 0;
  color: var(--accent-text);
  overflow-wrap: anywhere;
}

.said {
  color: var(--text-muted);
}
</style>
