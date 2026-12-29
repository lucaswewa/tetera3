<script setup lang="ts">
// Denoising in the live view (P3.12): one of the ISP's denoisers (P3.07), the temporal mean or
// the bilateral filter, chosen as the live view's node through `preview`'s `live_node` (P2.24),
// with its parameters, or none, which is the property's reset, not a write of null. Only the
// denoisers `live_nodes` lists are offered. A node of another kind in the live view is said, and
// a denoiser chosen takes its place; a node that failed, and was taken out, is said with why.
import { computed, ref, watch } from 'vue'
import { consume, messageOf, useConnectionStore, useThingsStore } from '../../api'
import Field from '../../ui/Field.vue'
import Notice from '../../ui/Notice.vue'
import NumberField from '../../ui/NumberField.vue'
import Select from '../../ui/Select.vue'
import { isNumber, isObject } from './records'
import { useFollowed, useServed } from './use'
import { why } from './words'

/** The preview's Thing, whose live view runs the node. */
const PREVIEW = 'preview'

/** A denoiser's parameter, as this part sets it. */
interface Parameter {
  /** Its name in the node's parameters. */
  readonly name: string
  /** Its label. */
  readonly label: string
  /** What it is. */
  readonly hint: string
  /** Whether it is a count. */
  readonly whole: boolean
  /** Its unit, if it has one. */
  readonly unit?: string
}

/** The ISP's denoisers, by their nodes' IDs, and the parameters this part sets. */
const DENOISERS: Readonly<Record<string, { label: string; parameters: readonly Parameter[] }>> = {
  'tetera.isp.temporal_mean': {
    label: 'Temporal mean',
    parameters: [
      {
        name: 'window',
        label: 'Frames averaged',
        hint: 'The mean starts again as the stage moves, or the camera is set otherwise.',
        whole: true,
      },
    ],
  },
  'tetera.isp.bilateral': {
    label: 'Bilateral filter',
    parameters: [
      {
        name: 'sigma_spatial',
        label: 'Spatial σ',
        hint: 'How far it reaches: twice this either way of a pixel.',
        whole: false,
        unit: 'px',
      },
      {
        name: 'sigma_range',
        label: 'Range σ',
        hint: 'A share of full scale: a difference well past it is an edge, and kept.',
        whole: false,
      },
    ],
  },
}

/** The choice of none. */
const NONE = 'none'

/** A node `live_nodes` lists, in what this part reads of it. */
interface Listed {
  readonly node: string
  readonly properties: Readonly<Record<string, Readonly<Record<string, unknown>>>>
}

const connection = useConnectionStore()
const things = useThingsStore()
const served = useServed(PREVIEW)
const nodes = useFollowed(PREVIEW, 'live_nodes')
const live = useFollowed(PREVIEW, 'live_node')
const failure = useFollowed(PREVIEW, 'live_node_error')

const listed = computed<Listed[]>(() => {
  const all = nodes.value.value
  if (!Array.isArray(all)) return []
  return all.filter(isObject).flatMap((one) => {
    if (typeof one.node !== 'string' || DENOISERS[one.node] === undefined) return []
    const schema = isObject(one.parameters) ? one.parameters : {}
    const properties = isObject(schema.properties) ? schema.properties : {}
    const kept = Object.fromEntries(
      Object.entries(properties).filter((entry): entry is [string, Record<string, unknown>] =>
        isObject(entry[1]),
      ),
    )
    return [{ node: one.node, properties: kept }]
  })
})

/** The live view's node now: its ID and parameters, none for none, undefined until read. */
const running = computed(() => {
  const value = live.value.value
  if (value === undefined) return undefined
  if (!isObject(value) || typeof value.node !== 'string') return null
  return { node: value.node, parameters: isObject(value.parameters) ? value.parameters : {} }
})

const chosen = computed(() => {
  const now = running.value
  return now === undefined || now === null ? NONE : now.node
})

/** A node in the live view that isn't one of the denoisers: said, as choosing replaces it. */
const other = computed(() => {
  const now = running.value
  return now !== undefined && now !== null && DENOISERS[now.node] === undefined
    ? now.node
    : undefined
})

const options = computed(() => [
  { value: NONE, label: 'None' },
  ...listed.value.map((one) => ({ value: one.node, label: DENOISERS[one.node]!.label })),
  ...(other.value === undefined ? [] : [{ value: other.value, label: other.value }]),
])

const setting = ref(false)
const refused = ref<string>()

/** Each parameter's value, as shown: the live node's, else its schema's default. */
const values = ref<Record<string, number>>({})
watch(
  [running, listed],
  () => {
    const now = running.value
    const node = listed.value.find((one) => one.node === now?.node)
    if (now === undefined || now === null || node === undefined) return
    const shown: Record<string, number> = {}
    for (const parameter of DENOISERS[node.node]!.parameters) {
      const given = now.parameters[parameter.name]
      const fallback = node.properties[parameter.name]?.default
      shown[parameter.name] = isNumber(given) ? given : isNumber(fallback) ? fallback : NaN
    }
    values.value = shown
  },
  { immediate: true },
)

/** The parameters `node` is run with: the defaults, its schema's, unless `given`. */
function parametersOf(node: string, given: Readonly<Record<string, number>> = {}) {
  const schema = listed.value.find((one) => one.node === node)
  const out: Record<string, number> = {}
  for (const parameter of DENOISERS[node]?.parameters ?? []) {
    const value = given[parameter.name] ?? schema?.properties[parameter.name]?.default
    if (isNumber(value)) out[parameter.name] = value
  }
  return out
}

async function choose(node: string): Promise<void> {
  if (node === chosen.value) return
  setting.value = true
  refused.value = undefined
  try {
    if (node === NONE) {
      const td = connection.descriptions?.[PREVIEW]
      if (td === undefined) return
      await consume(connection.client, PREVIEW, td).resetProperty('live_node')
      await things.thing(PREVIEW)?.read('live_node')
    } else {
      const took = await live.write({ node, parameters: parametersOf(node) })
      if (!took) refused.value = live.refusal.value
    }
  } catch (e) {
    refused.value = why(messageOf(e))
  } finally {
    setting.value = false
  }
}

async function change(parameter: Parameter, value: number): Promise<void> {
  const now = running.value
  if (now === undefined || now === null || Number.isNaN(value)) return
  setting.value = true
  refused.value = undefined
  try {
    const given = { ...values.value, [parameter.name]: value }
    const took = await live.write({ node: now.node, parameters: parametersOf(now.node, given) })
    if (!took) refused.value = live.refusal.value
  } catch (e) {
    refused.value = why(messageOf(e))
  } finally {
    setting.value = false
  }
}

/** A parameter's range, as its schema gives it. */
function rangeOf(parameter: Parameter): { min?: number; max?: number } {
  const schema = listed.value.find((one) => one.node === chosen.value)?.properties[parameter.name]
  return {
    ...(isNumber(schema?.minimum) ? { min: schema.minimum } : {}),
    ...(isNumber(schema?.maximum) ? { max: schema.maximum } : {}),
  }
}

const failed = computed(() => {
  const value = failure.value.value
  return isObject(value) && typeof value.error === 'string'
    ? { node: typeof value.node === 'string' ? value.node : 'Its node', error: value.error }
    : undefined
})
</script>

<template>
  <section v-if="served === true" class="calibration-part" aria-labelledby="settings-denoising">
    <h3 id="settings-denoising">Denoising in the live view</h3>
    <p>
      The live view can smooth the camera’s noise: by the mean of the last frames, while nothing
      moves, or by a bilateral filter, which keeps the edges. Captures are left as they are.
    </p>
    <p v-if="nodes.unread.value !== undefined" class="said">
      The live view’s nodes can’t be read: {{ nodes.unread.value }}
    </p>
    <p v-else-if="nodes.value.value !== undefined && listed.length === 0" class="said">
      This microscope has no denoiser for the live view.
    </p>
    <template v-else-if="running !== undefined">
      <div class="fields">
        <Field label="Denoiser">
          <Select
            :model-value="chosen"
            :options="options"
            :disabled="setting"
            @update:model-value="choose"
          />
        </Field>
        <template v-if="DENOISERS[chosen] !== undefined">
          <Field
            v-for="parameter in DENOISERS[chosen]!.parameters"
            :key="parameter.name"
            :label="parameter.label"
            :hint="parameter.hint"
          >
            <NumberField
              :model-value="values[parameter.name] ?? NaN"
              :whole="parameter.whole"
              :step="parameter.whole ? 1 : 0.01"
              :unit="parameter.unit"
              v-bind="rangeOf(parameter)"
              :disabled="setting"
              @update:model-value="(value: number) => change(parameter, value)"
            />
          </Field>
        </template>
      </div>
      <p v-if="other !== undefined" class="said">
        The live view runs another node now, {{ other }}: a denoiser chosen takes its place.
      </p>
    </template>
    <p v-else class="said" role="status">Reading the live view’s node…</p>
    <p v-if="refused !== undefined" class="error" role="alert">
      The live view refused it: {{ refused }}
    </p>
    <Notice v-if="failed !== undefined" tone="danger" title="The live view’s node failed">
      {{ failed.node }} was taken out, and the live view goes on without it: {{ failed.error }}
    </Notice>
  </section>
</template>

<style scoped>
.calibration-part {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.calibration-part > p,
.calibration-part > :deep(.notice) {
  max-inline-size: 40rem;
}

.fields {
  display: grid;
  gap: var(--space-3);
  inline-size: min(100%, 24rem);
}

.said {
  color: var(--text-muted);
}

.error {
  color: var(--danger);
  font-size: var(--font-size-small);
}
</style>
