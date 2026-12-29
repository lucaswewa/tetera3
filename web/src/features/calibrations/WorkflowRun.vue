<script setup lang="ts">
// A calibration's run from Settings (P3.12): its workflow's Thing's `run` (ADR-0012, ADR-0014),
// with settings for this run alone where the part gives them, as P1.12's buttons run an action.
// It asks first, saying what the run does, how long it takes and what must be under the
// objective. While it runs, its progress shows in a dialog, with the live image where the part
// asks, which may be hidden, the run going on; it can be cancelled. Its end is said beside it:
// what it found, its cancelling, the microscope busy with what holds it, or why it failed. A run
// already going as the part is shown, started from another window, is followed the same way.
// Each end is told to the part, which reads its record again.
//
// Ported from microscope's ActionButton.vue, as P1.12's ButtonView.vue was, in the shape of
// `web/src/settings/MappingSettings.vue`'s calibrate button: a question, then a dialog of its
// progress and its stream.
import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { ApiError, consume, messageOf, useConnectionStore, type Invocation } from '../../api'
import Button, { type ButtonKind } from '../../ui/Button.vue'
import Dialog from '../../ui/Dialog.vue'
import Notice, { type Tone } from '../../ui/Notice.vue'
import { LiveImage } from '../live-image'
import { isObject } from './records'
import { why } from './words'

const props = withDefaults(
  defineProps<{
    /** The workflow's Thing, by its ID. */
    workflow: string
    /** What its button says, and its dialogs' title: an imperative, as `Take darks`. */
    label: string
    /** What it does, as its question says it before it runs. */
    about: string
    /** What its success is called: `Darks taken`. */
    done: string
    /** Settings for this run alone, in place of those kept. */
    settings?: Readonly<Record<string, unknown>>
    /** Its button's kind. */
    kind?: ButtonKind
    /** Why it can't run now, if it can't: its button is then off, and this said beside it. */
    blocked?: string | undefined
    /** Whether its progress shows the live image. */
    live?: boolean
    /** What is done before it runs, as switching the light off: a throw stops it. */
    before?: (() => Promise<void>) | undefined
    /** What is done once it has ended, however it ended, as switching the light on again. */
    after?: (() => Promise<void>) | undefined
  }>(),
  {
    settings: () => ({}),
    kind: 'outlined',
    blocked: undefined,
    live: false,
    before: undefined,
    after: undefined,
  },
)
const emit = defineEmits<{
  /** It ended: its job, if it succeeded. */
  ended: [job: unknown]
}>()

/** How its last run ended, as its notice says it. */
interface Outcome {
  readonly tone: Tone
  readonly title: string
  readonly text?: string | undefined
}

const connection = useConnectionStore()
const described = computed(() => connection.descriptions?.[props.workflow])
const asking = ref(false)
const starting = ref(false)
const running = shallowRef<Invocation>()
const cancelling = ref(false)
const watching = ref(false)
const log = ref<readonly string[]>([])
const outcome = ref<Outcome>()
const busy = computed(() => starting.value || running.value !== undefined)
const latest = computed(() =>
  starting.value ? 'Starting…' : (log.value[log.value.length - 1] ?? 'Running…'),
)

/** How far it has gone, from its latest line that leads with a percentage: none if none does. */
const fraction = computed(() => {
  for (const line of [...log.value].reverse()) {
    const percent = /^(\d{1,3})%/.exec(line)?.[1]
    if (percent !== undefined) return Math.min(Number(percent), 100) / 100
  }
  return undefined
})

/** A sentence of `label` in a failure's title: `Couldn’t take darks`. */
const lowered = computed(() => props.label.charAt(0).toLowerCase() + props.label.slice(1))

/** What its job says it did, in a sentence: none if it says nothing. */
function summaryOf(job: unknown): string | undefined {
  if (!isObject(job) || !isObject(job.result)) return undefined
  const summary = job.result.summary
  return typeof summary === 'string' && summary !== '' ? summary : undefined
}

function failed(error: unknown): Outcome {
  if (error instanceof ApiError && error.kind === 'cancelled') {
    return { tone: 'info', title: `${props.label}: cancelled` }
  }
  if (error instanceof ApiError && error.kind === 'busy') {
    return { tone: 'warning', title: 'The microscope is busy', text: why(messageOf(error)) }
  }
  return { tone: 'danger', title: `Couldn’t ${lowered.value}`, text: why(messageOf(error)) }
}

/** Whether the part is gone: a run it switched something for is followed to its end still. */
let gone = false

/** Follows `invocation` to its end, says how it ended, and tells the part. */
async function follow(invocation: Invocation, after?: () => Promise<void>): Promise<void> {
  running.value = invocation
  cancelling.value = false
  try {
    const job = await invocation.output()
    outcome.value = { tone: 'success', title: props.done, text: summaryOf(job) }
    emit('ended', job)
  } catch (e) {
    if (!(e instanceof ApiError && e.kind === 'aborted')) {
      outcome.value = failed(e)
      emit('ended', undefined)
    }
  } finally {
    running.value = undefined
    watching.value = false
    await finishing(after)
  }
}

/** Does what is done after a run, saying if it couldn't. */
async function finishing(after?: () => Promise<void>): Promise<void> {
  if (after === undefined) return
  try {
    await after()
  } catch (e) {
    outcome.value = { tone: 'danger', title: `${props.done}, but…`, text: why(messageOf(e)) }
  }
}

async function run(): Promise<void> {
  const td = described.value
  if (td === undefined || busy.value) return
  starting.value = true
  outcome.value = undefined
  log.value = []
  const after = props.after
  let started = false
  try {
    await props.before?.()
    const thing = consume(connection.client, props.workflow, td)
    const invocation = await thing.invokeAction(
      'run',
      { settings: { ...props.settings } },
      { onUpdate: (record) => (log.value = record.log.map((entry) => entry.message)) },
    )
    started = true
    log.value = invocation.record.log.map((entry) => entry.message)
    starting.value = false
    watching.value = !gone
    await follow(invocation, after)
  } catch (e) {
    outcome.value = failed(e)
    emit('ended', undefined)
    if (!started) await finishing(after)
  } finally {
    starting.value = false
  }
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

/** A run already going, as from another window: followed, its dialog shut. */
async function resume(td: NonNullable<typeof described.value>): Promise<void> {
  try {
    const going = await consume(connection.client, props.workflow, td).ongoing('run', {
      onUpdate: (record) => (log.value = record.log.map((entry) => entry.message)),
    })
    const first = going[0]
    if (first === undefined || busy.value || gone) {
      going.forEach((one) => one.stop())
      return
    }
    going.slice(1).forEach((one) => one.stop())
    log.value = []
    await follow(first)
  } catch {
    // None can be listed: none is followed, and a new one can still run.
  }
}
watch(
  described,
  (td) => {
    if (td !== undefined && !busy.value) void resume(td)
  },
  { immediate: true },
)

// Gone from the page, it stops following its run, which goes on on the service; unless it
// switched something for the run, which it switches back once the run ends.
onScopeDispose(() => {
  gone = true
  watching.value = false
  if (props.after === undefined || !busy.value) running.value?.stop()
})
</script>

<template>
  <div class="workflow-run">
    <div class="row">
      <Button
        :label="label"
        :kind="kind"
        :disabled="busy || described === undefined || blocked !== undefined"
        @click="asking = true"
      />
      <Button
        v-if="running !== undefined && !watching"
        :label="cancelling ? 'Cancelling…' : 'Cancel'"
        :disabled="cancelling"
        @click="cancel"
      />
    </div>
    <p v-if="blocked !== undefined && !busy" class="blocked">{{ blocked }}</p>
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
    <Dialog v-model:open="asking" :title="label" :description="about">
      <div class="question"><slot /></div>
      <template #buttons>
        <Button label="Cancel" @click="asking = false" />
        <Button kind="primary" :label="label" @click="confirmed" />
      </template>
    </Dialog>
    <Dialog
      v-model:open="watching"
      :title="label"
      description="Its progress, as the microscope tells it. Hidden, it runs on."
    >
      <div v-if="live" class="image">
        <LiveImage label="The live image, small" :show-rate="false" />
      </div>
      <progress
        class="running"
        :aria-label="`${label}: how far it has gone`"
        :value="fraction"
        max="1"
      />
      <div class="log" role="log" :aria-label="`${label}: its log`">
        <ul v-if="log.length > 0">
          <li v-for="(message, n) in log" :key="n">{{ message }}</li>
        </ul>
      </div>
      <template #buttons>
        <Button label="Hide" @click="watching = false" />
        <Button
          :label="cancelling ? 'Cancelling…' : 'Cancel'"
          :disabled="cancelling || running === undefined"
          @click="cancel"
        />
      </template>
    </Dialog>
  </div>
</template>

<style scoped>
.workflow-run {
  display: grid;
  justify-items: start;
  gap: var(--space-2);
  min-width: 0;
}

.workflow-run > :deep(.notice) {
  justify-self: stretch;
  max-inline-size: 40rem;
}

.row {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
}

.status,
.blocked {
  color: var(--text-muted);
  font-size: var(--font-size-small);
  max-inline-size: 40rem;
}

.question {
  display: grid;
  gap: var(--space-2);
}

.question:empty {
  display: none;
}

.image {
  inline-size: 100%;
  max-inline-size: 20rem;
  aspect-ratio: 4 / 3;
  overflow: hidden;
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-control);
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
