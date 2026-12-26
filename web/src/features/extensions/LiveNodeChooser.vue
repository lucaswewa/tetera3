<script setup lang="ts">
// The live view's node (P2.17): which node the preview runs on every frame of the live view, for
// every stream and window (P2.24), chosen from those it offers, `live_nodes`, which the packages
// loaded provide; with its parameters, drawn as a form from their schema where it is a plain
// object's, else written as JSON (`live-node.ts`). "Use it" writes `live_node`; "Clear" resets
// it, as teta-wot refuses a `null` body. A choice refused says each problem by its parameter,
// in the preview's words. A node that fails as it runs is taken out, and `live_node_error`,
// observed, says why. Beside it, the live image, small, shows what the node does.
import { computed, ref, useId, watch } from 'vue'
import { messageOf, useConnectionStore, useProperty, useThing, useThingsStore } from '../../api'
import Button from '../../ui/Button.vue'
import Field from '../../ui/Field.vue'
import Notice from '../../ui/Notice.vue'
import NumberField from '../../ui/NumberField.vue'
import Select from '../../ui/Select.vue'
import Switch from '../../ui/Switch.vue'
import { LiveImage } from '../live-image'
import { EVERY } from './extensions'
import {
  PREVIEW,
  choiceKey,
  formOf,
  parametersFrom,
  parametersOf,
  parametersSaid,
  problemsOf,
  startingValues,
  type LiveNode,
  type LiveNodeError,
  type Offered,
  type Parameter,
  type Problem,
  type Values,
} from './live-node'

const connection = useConnectionStore()
const things = useThingsStore()
const preview = useThing(PREVIEW)
const nodesRead = useProperty(PREVIEW, 'live_nodes', EVERY)
const nodeRead = useProperty(PREVIEW, 'live_node', EVERY)
const errorRead = useProperty(PREVIEW, 'live_node_error', EVERY)
const ids = { json: useId(), jsonHint: useId(), jsonError: useId(), text: useId() }

const served = computed(() => connection.descriptions?.[PREVIEW] !== undefined)

/** The nodes offered, once read. */
const offered = computed(() => {
  const state = nodesRead.state.value
  return state?.known === true ? (state.value as Offered[]) : undefined
})

/** The node the live view runs now, once read: null for none. */
const current = computed(() => {
  const state = nodeRead.state.value
  return state?.known === true ? (state.value as LiveNode | null) : undefined
})

/** Why the last node was taken out, if one was since a node was last chosen. */
const takenOut = computed(() => (errorRead.state.value?.value ?? null) as LiveNodeError | null)

/** The node chosen in the form, by its ID. */
const chosen = ref('')
/** What the form holds of its parameters, for a node whose schema it draws. */
const values = ref<Values>({})
/** Its parameters as JSON, for any other. */
const json = ref('{}')
/** Why the JSON isn't parameters, if it isn't. */
const unreadable = ref<string>()
/** The problems the preview found with the last choice. */
const problems = ref<readonly Problem[]>([])
/** Why the last write or reset failed otherwise. */
const failed = ref<string>()
const writing = ref(false)

const node = computed(() => offered.value?.find((one) => one.node === chosen.value))
const form = computed(() => (node.value === undefined ? undefined : formOf(node.value.parameters)))
const options = computed(() =>
  (offered.value ?? []).map((one) => ({ value: one.node, label: `${one.node} ${one.version}` })),
)

/** Fills the form for the node `id`: as the live view runs it now, if it does, else empty. */
function fill(id: string): void {
  const found = offered.value?.find((one) => one.node === id)
  const given = current.value?.node === id ? current.value.parameters : {}
  const drawn = found === undefined ? undefined : formOf(found.parameters)
  values.value = drawn === undefined ? {} : startingValues(drawn, given)
  json.value = JSON.stringify(given, null, 2)
  unreadable.value = undefined
  problems.value = []
  failed.value = undefined
}

// Once both are first read: the node the live view runs, else the first offered.
let filled = false
watch(
  [offered, current],
  ([nodes, now]) => {
    if (filled || nodes === undefined || now === undefined) return
    filled = true
    chosen.value = now?.node ?? nodes[0]?.node ?? ''
    fill(chosen.value)
  },
  { immediate: true },
)

function choose(id: string): void {
  chosen.value = id
  fill(id)
}

/** What the form holds of `parameter`, as its control takes it. */
const numberOf = (p: Parameter) => values.value[p.name] as number
const switchOf = (p: Parameter) => values.value[p.name] as boolean
const textOf = (p: Parameter) => values.value[p.name] as string
const set = (p: Parameter, value: number | boolean | string) =>
  (values.value = { ...values.value, [p.name]: value })

/** The options of a parameter of a few values. */
const choicesOf = (p: Parameter & { kind: 'choice' }) =>
  p.options.map((option) => ({
    value: choiceKey(option),
    label: typeof option === 'string' ? option : JSON.stringify(option),
  }))

/** What the preview said of `parameter`, if anything. */
const problemOf = (name: string) =>
  problems.value
    .filter((p) => p.parameter === name)
    .map((p) => p.words)
    .join('; ') || undefined

/** The problems not at a parameter the form draws: with the whole choice, or as JSON. */
const otherProblems = computed(() =>
  problems.value.filter(
    (p) =>
      form.value === undefined ||
      p.parameter === undefined ||
      !form.value.some((f) => f.name === p.parameter),
  ),
)

/** The node now, in words. */
const currentSaid = computed(() => {
  const now = current.value
  if (now === undefined || now === null) return undefined
  const by = offered.value?.find((one) => one.node === now.node)
  const parameters = parametersSaid(now.parameters)
  return {
    node: now.node,
    rest: [
      by === undefined ? '' : ` ${by.version}, by ${by.by}`,
      parameters ? `: ${parameters}` : '',
    ]
      .join('')
      .concat('.'),
  }
})

async function readAgain(): Promise<void> {
  await things.thing(PREVIEW)?.read('live_node')
}

/** Writes the node chosen, with its parameters, for the live view to run. */
async function use(): Promise<void> {
  const thing = preview.value
  const chosenNode = node.value
  if (thing === undefined || chosenNode === undefined || writing.value) return
  let parameters: Record<string, unknown>
  if (form.value !== undefined) {
    parameters = parametersOf(form.value, values.value)
  } else {
    const read = parametersFrom(json.value)
    if ('why' in read) {
      unreadable.value = read.why
      return
    }
    parameters = read.parameters
  }
  writing.value = true
  unreadable.value = undefined
  problems.value = []
  failed.value = undefined
  try {
    await thing.write('live_node', { node: chosenNode.node, parameters })
  } catch (error) {
    const found = problemsOf(error)
    if (found.length > 0) problems.value = found
    else failed.value = messageOf(error)
  } finally {
    writing.value = false
  }
  await readAgain()
}

/** Clears the live view's node. */
async function clear(): Promise<void> {
  const thing = preview.value
  if (thing === undefined || writing.value) return
  writing.value = true
  problems.value = []
  failed.value = undefined
  try {
    await thing.reset('live_node')
  } catch (error) {
    failed.value = messageOf(error)
  } finally {
    writing.value = false
  }
  await readAgain()
}
</script>

<template>
  <section class="part" aria-labelledby="extensions-live-node">
    <h3 id="extensions-live-node" class="part-title">The live view’s node</h3>
    <p v-if="!served" class="said">This microscope has no live view.</p>
    <template v-else>
      <p>
        A node the live view runs on each frame, in every window, from those the packages loaded
        provide. The microscope keeps it for everyone; cleared, the live view is as it was.
      </p>
      <Notice v-if="takenOut !== null" tone="warning" title="The node was taken out" live>
        <p>{{ takenOut.node }}: {{ takenOut.error }}</p>
      </Notice>
      <p v-if="current === undefined" class="said" role="status">Reading the live view’s node…</p>
      <p v-else-if="currentSaid === undefined" class="now" data-live-node>
        The live view runs no node.
      </p>
      <p v-else class="now" data-live-node>
        The live view runs <strong>{{ currentSaid.node }}</strong>{{ currentSaid.rest }}
      </p>
      <div class="chooser">
        <div class="column">
          <p
            v-if="offered === undefined && nodesRead.state.value?.unread !== undefined"
            class="said"
          >
            The nodes couldn’t be read: {{ nodesRead.state.value?.unread }}
          </p>
          <p v-else-if="offered === undefined" class="said" role="status">Reading the nodes…</p>
          <p v-else-if="offered.length === 0" class="said">No node can run in the live view.</p>
          <template v-else>
            <Field
              label="Node"
              :hint="node === undefined ? undefined : `${node.summary} From ${node.by}.`"
            >
              <Select
                :model-value="chosen"
                :options="options"
                :disabled="writing"
                @update:model-value="choose"
              />
            </Field>
            <fieldset v-if="form !== undefined" class="parameters">
              <legend class="legend">Its parameters</legend>
              <p v-if="form.length === 0" class="hint">It takes none.</p>
              <template v-for="p in form" :key="`${chosen}/${p.name}`">
                <Field
                  v-if="p.kind === 'number'"
                  :label="p.label"
                  :hint="p.hint"
                  :error="problemOf(p.name)"
                >
                  <NumberField
                    :model-value="numberOf(p)"
                    :whole="p.whole"
                    :min="p.min"
                    :max="p.max"
                    :optional="!p.required"
                    :disabled="writing"
                    @update:model-value="(v: number) => set(p, v)"
                  />
                </Field>
                <Field
                  v-else-if="p.kind === 'boolean'"
                  :label="p.label"
                  :hint="p.hint"
                  :error="problemOf(p.name)"
                >
                  <Switch
                    :model-value="switchOf(p)"
                    :disabled="writing"
                    @update:model-value="(v: boolean) => set(p, v)"
                  />
                </Field>
                <Field
                  v-else-if="p.kind === 'choice'"
                  :label="p.label"
                  :hint="p.hint"
                  :error="problemOf(p.name)"
                >
                  <Select
                    :model-value="textOf(p)"
                    :options="choicesOf(p)"
                    :disabled="writing"
                    @update:model-value="(v: string) => set(p, v)"
                  />
                </Field>
                <div v-else class="field">
                  <label class="label" :for="`${ids.text}-${p.name}`">{{ p.label }}</label>
                  <input
                    :id="`${ids.text}-${p.name}`"
                    class="input"
                    type="text"
                    autocomplete="off"
                    :value="textOf(p)"
                    :aria-invalid="problemOf(p.name) === undefined ? undefined : 'true'"
                    :disabled="writing"
                    @input="set(p, ($event.target as HTMLInputElement).value)"
                  />
                  <p v-if="p.hint !== undefined" class="hint">{{ p.hint }}</p>
                  <p v-if="problemOf(p.name) !== undefined" class="error">
                    {{ problemOf(p.name) }}
                  </p>
                </div>
              </template>
            </fieldset>
            <div v-else class="field">
              <label class="label" :for="ids.json">Its parameters, as JSON</label>
              <textarea
                :id="ids.json"
                v-model="json"
                class="input area"
                rows="6"
                spellcheck="false"
                :aria-describedby="unreadable === undefined ? ids.jsonHint : ids.jsonError"
                :aria-invalid="unreadable === undefined ? undefined : 'true'"
                :disabled="writing"
              />
              <p :id="ids.jsonHint" class="hint">An object, as the node’s schema describes it.</p>
              <p v-if="unreadable !== undefined" :id="ids.jsonError" class="error" role="alert">
                {{ unreadable }}
              </p>
            </div>
            <div v-if="otherProblems.length > 0" class="problems" role="alert">
              <p>The preview refused it:</p>
              <ul>
                <li v-for="(p, n) in otherProblems" :key="n">
                  {{ p.parameter === undefined ? p.words : `${p.parameter}: ${p.words}` }}
                </li>
              </ul>
            </div>
            <p v-else-if="problems.length > 0" class="error" role="alert">
              The preview refused it, as each parameter above says.
            </p>
            <p v-if="failed !== undefined" class="error" role="alert">{{ failed }}</p>
            <div class="actions">
              <Button
                kind="primary"
                :label="writing ? 'Writing…' : 'Use it'"
                :disabled="node === undefined || writing"
                @click="use"
              />
              <Button
                label="Clear"
                :disabled="current === undefined || current === null || writing"
                @click="clear"
              />
            </div>
          </template>
        </div>
        <div class="image">
          <LiveImage label="The live view, small" :show-rate="false" />
        </div>
      </div>
    </template>
  </section>
</template>

<style scoped src="../../ui/input.css"></style>
<style scoped>
.part {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.part > p {
  max-inline-size: 40rem;
}

.said {
  color: var(--text-muted);
}

.now {
  overflow-wrap: anywhere;
}

.chooser {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-6);
  align-items: flex-start;
}

.column {
  display: flex;
  flex: 1 1 18rem;
  flex-direction: column;
  gap: var(--space-3);
  max-inline-size: 26rem;
}

.parameters {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
  min-inline-size: 0;
  margin: 0;
  padding: 0;
  border: none;
}

.legend {
  margin-block-end: var(--space-2);
  padding: 0;
  font-weight: var(--weight-semibold);
}

.field {
  display: grid;
  gap: var(--space-1);
}

.label {
  font-weight: var(--weight-semibold);
}

.area {
  height: auto;
  padding: var(--space-2);
  font-family: ui-monospace, 'Cascadia Mono', Consolas, monospace;
  font-size: var(--font-size-small);
  resize: vertical;
}

.hint {
  color: var(--text-muted);
  font-size: var(--font-size-small);
}

.error,
.problems {
  color: var(--danger);
  font-size: var(--font-size-small);
}

.problems ul {
  margin: var(--space-1) 0 0;
  padding-inline-start: var(--space-4);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
}

.image {
  flex: 0 1 16rem;
  inline-size: 16rem;
  max-inline-size: 100%;
  aspect-ratio: 4 / 3;
  overflow: hidden;
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-control);
}
</style>
