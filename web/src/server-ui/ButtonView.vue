<script setup lang="ts">
// A `button` (ADR-0011), on P0.03's Button, that invokes its action with its input through
// P1.10's client. A question to answer first is asked in a dialog. Before the action starts,
// each change a field holds back, and each write on its way, is done (`settled`), so that it
// runs with the settings as they are shown. While it runs, its latest message shows beside it,
// or its log in a dialog, with a camera's small live stream if the panel names one; the dialog
// may be hidden, and the action runs on. It can be cancelled, unless the panel says not. Its end
// is told beside it, in a notice: what the panel says when it succeeds, its cancelling, or why
// it failed. One that changes the panel asks for it to be read again (`refresh`).
//
// Ported from microscope's ActionButton.vue: notices in place of its toasts, Dialog in place of
// its confirmation, and P1.10's Invocation.
import { computed, onScopeDispose, ref, shallowRef } from 'vue'
import { ApiError, consume, messageOf, useConnectionStore, type Invocation } from '../api'
import Button from '../ui/Button.vue'
import Dialog from '../ui/Dialog.vue'
import Notice, { type Tone } from '../ui/Notice.vue'
import BrokenView from './BrokenView.vue'
import StreamView from './StreamView.vue'
import { lacking } from './bound'
import { outputWords } from './format'
import { thingOf, type ButtonElement } from './types'
import { settled } from './writes'

const props = defineProps<{ element: ButtonElement; own: string }>()
const emit = defineEmits<{ refresh: [] }>()
const connection = useConnectionStore()
const thing = thingOf(props.element.thing, props.own)

const broken = computed(() => {
  const all = connection.descriptions
  const served = all === undefined ? undefined : all[thing] !== undefined
  const why = lacking(thing, `action “${props.element.action}”`, served)
  if (props.element.broken === true) return why
  if (all === undefined) return undefined
  return all[thing]?.actions?.[props.element.action] === undefined ? why : undefined
})

const has = (text: string | null | undefined): text is string =>
  text !== undefined && text !== null && text !== ''
const inDialog = props.element.progress === 'dialog'
const cancellable = props.element.cancellable !== false

/** What the panel's input sends: nothing for none, so that the client sends what the action takes. */
function inputOf(input: unknown): unknown {
  const empty =
    typeof input === 'object' &&
    input !== null &&
    !Array.isArray(input) &&
    Object.keys(input).length === 0
  return empty ? undefined : input
}

/** How its last run ended, as its notice says it. */
interface Outcome {
  readonly tone: Tone
  readonly title: string
  readonly text?: string
}

const asking = ref(false)
const starting = ref(false)
const running = shallowRef<Invocation>()
const cancelling = ref(false)
const watching = ref(false)
const log = ref<readonly string[]>([])
const outcome = ref<Outcome>()
const busy = computed(() => starting.value || running.value !== undefined)
/** Whether its Thing is described yet: until it is, it can't run. */
const described = computed(() => connection.descriptions?.[thing] !== undefined)
const latest = computed(() =>
  starting.value ? 'Starting…' : (log.value[log.value.length - 1] ?? 'Running…'),
)

function succeeded(output: unknown): Outcome | undefined {
  const { success } = props.element
  if (success === 'output') return { tone: 'success', title: outputWords(output) }
  if (typeof success === 'object' && success !== null) {
    return { tone: 'success', title: success.message }
  }
  return undefined
}

function failed(error: unknown): Outcome {
  const { label } = props.element
  if (error instanceof ApiError && error.kind === 'cancelled') {
    return { tone: 'info', title: `${label}: cancelled` }
  }
  if (error instanceof ApiError && error.kind === 'busy') {
    return { tone: 'warning', title: `${label} didn’t run`, text: messageOf(error) }
  }
  return { tone: 'danger', title: `${label} failed`, text: messageOf(error) }
}

async function run(): Promise<void> {
  const description = connection.descriptions?.[thing]
  if (description === undefined || busy.value) return
  starting.value = true
  cancelling.value = false
  outcome.value = undefined
  log.value = []
  try {
    await settled()
    const target = consume(connection.client, thing, description)
    const invocation = await target.invokeAction(
      props.element.action,
      inputOf(props.element.input),
      { onUpdate: (record) => (log.value = record.log.map((entry) => entry.message)) },
    )
    log.value = invocation.record.log.map((entry) => entry.message)
    running.value = invocation
    starting.value = false
    watching.value = inDialog
    const output = await invocation.output()
    outcome.value = succeeded(output)
    if (props.element.refresh === true) emit('refresh')
  } catch (e) {
    outcome.value = failed(e)
  } finally {
    starting.value = false
    running.value = undefined
    watching.value = false
  }
}

function press(): void {
  if (busy.value) return
  if (has(props.element.confirm)) asking.value = true
  else void run()
}

function confirmed(): void {
  asking.value = false
  void run()
}

function cancel(): void {
  const invocation = running.value
  if (invocation === undefined || cancelling.value) return
  cancelling.value = true
  void invocation.cancel().catch(() => (cancelling.value = false))
}

// Gone from the page, it stops following its run, which goes on on the service.
onScopeDispose(() => running.value?.stop())
</script>

<template>
  <BrokenView v-if="broken !== undefined" :label="element.label" :why="broken" />
  <div v-else class="button-view">
    <div class="row">
      <Button
        :label="element.label"
        :kind="element.secondary === true ? 'outlined' : 'primary'"
        :disabled="busy || !described"
        @click="press"
      />
      <Button
        v-if="running !== undefined && !watching && cancellable"
        :label="cancelling ? 'Cancelling…' : 'Cancel'"
        :disabled="cancelling"
        @click="cancel"
      />
    </div>
    <p v-if="busy && !watching" class="status" role="status">{{ latest }}</p>
    <Notice
      v-if="outcome !== undefined"
      :tone="outcome.tone"
      :title="outcome.title"
      live
      dismissible
      @dismiss="outcome = undefined"
    >
      <template v-if="outcome.text !== undefined" #default>{{ outcome.text }}</template>
    </Notice>
    <Dialog
      v-if="has(element.confirm)"
      v-model:open="asking"
      :title="element.label"
      :description="element.confirm"
    >
      <template #buttons>
        <Button label="Cancel" @click="asking = false" />
        <Button kind="primary" :label="element.label" @click="confirmed" />
      </template>
    </Dialog>
    <Dialog
      v-if="inDialog"
      v-model:open="watching"
      :title="element.label"
      description="Its progress, as the service tells it. Hidden, it runs on."
    >
      <StreamView
        v-if="has(element.stream)"
        :camera="element.stream"
        :label="`The live image from ${element.stream}`"
      />
      <progress class="running" :aria-label="`${element.label}: running`" />
      <div class="log" role="log" :aria-label="`${element.label}: its log`">
        <ul v-if="log.length > 0">
          <li v-for="(message, n) in log" :key="n">{{ message }}</li>
        </ul>
      </div>
      <template #buttons>
        <Button label="Hide" @click="watching = false" />
        <Button
          v-if="cancellable"
          :label="cancelling ? 'Cancelling…' : 'Cancel'"
          :disabled="cancelling"
          @click="cancel"
        />
      </template>
    </Dialog>
  </div>
</template>

<style scoped>
.button-view {
  display: grid;
  justify-items: start;
  gap: var(--space-2);
  min-width: 0;
}

.row {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
}

.status {
  color: var(--text-muted);
  font-size: var(--font-size-small);
}

.running {
  inline-size: 100%;
  accent-color: var(--accent-fill);
}

.log ul {
  display: grid;
  gap: var(--space-1);
  max-height: 12rem;
  overflow-y: auto;
  padding-inline-start: var(--space-6);
  font-size: var(--font-size-small);
}
</style>
