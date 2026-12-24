<script setup lang="ts">
// The light (P1.26): the illumination's LED on or off, and its level where it dims, as P1.17's
// `illumination` Thing sets them, with `set_led`, which takes the instrument lock. What it is is
// kept up from the Thing's `led_on` and `light`; whether it dims is read once, from its
// `capabilities`. A level is sent once the slider stops for a moment, or as it is let go; the
// latest change asked for waits for the one before it, in place of any that waited. What was
// asked shows at once, and goes back if the light refused it. A microscope with no light says so.
import { computed, onBeforeUnmount, ref, shallowRef, watch } from 'vue'
import {
  ApiError,
  consume,
  messageOf,
  useConnectionStore,
  useProperty,
  useThingsStore,
} from '../../api'
import { DEBOUNCE } from '../../server-ui'
import Field from '../../ui/Field.vue'
import Notice from '../../ui/Notice.vue'
import Slider from '../../ui/Slider.vue'
import Switch from '../../ui/Switch.vue'
import { LIGHT, channelLight, ledChannel, type SetLed } from './light'

const connection = useConnectionStore()
const things = useThingsStore()
const live = computed(() => things.thing(LIGHT))
const thing = computed(() => {
  const td = connection.descriptions?.[LIGHT]
  return td === undefined ? undefined : consume(connection.client, LIGHT, td)
})
const ledOn = useProperty(LIGHT, 'led_on')
const light = useProperty(LIGHT, 'light')
watch(
  live,
  (found) => {
    if (found?.readable('capabilities') === true) void found.read('capabilities')
  },
  { immediate: true },
)

const led = computed(() => ledChannel(live.value?.properties.capabilities?.value))
const lit = computed(() =>
  led.value === undefined ? undefined : channelLight(light.state.value?.value, led.value.name),
)

/** On or off as asked, until the light has answered. */
const askedOn = ref<boolean>()
const on = computed(() => askedOn.value ?? ledOn.state.value?.value === true)
/** The level the slider was moved to, %, until the light shows it. */
const draft = ref<number>()
const percent = computed(() => draft.value ?? Math.round((lit.value?.level ?? 0) * 100))

const failure = shallowRef<{ title: string; message: string }>()
let waiting: SetLed | undefined
let sending = false

function ask(input: SetLed): void {
  waiting = input
  if (!sending) void send()
}

async function send(): Promise<void> {
  sending = true
  while (waiting !== undefined) {
    const input = waiting
    waiting = undefined
    try {
      await thing.value?.run('set_led', input)
      failure.value = undefined
    } catch (error) {
      const locked = error instanceof ApiError && error.kind === 'busy'
      failure.value = {
        title: locked ? 'The microscope is busy' : 'The light didn’t change',
        message: messageOf(error),
      }
      askedOn.value = undefined
      draft.value = undefined
    }
  }
  sending = false
  // What was asked shows until the light shows it, which it may have done already.
  if (askedOn.value === (ledOn.state.value?.value === true)) askedOn.value = undefined
  const shown = lit.value === undefined ? undefined : Math.round(lit.value.level * 100)
  if (timer === undefined && draft.value === shown) draft.value = undefined
}

function turn(next: boolean): void {
  askedOn.value = next
  ask({ led_on: next })
}

let timer: ReturnType<typeof setTimeout> | undefined

function slid(next: number): void {
  draft.value = next
  clearTimeout(timer)
  timer = setTimeout(level, DEBOUNCE)
}

/** Sends the level the slider was moved to: once it stops, or as it is let go. */
function level(): void {
  clearTimeout(timer)
  timer = undefined
  if (draft.value !== undefined) ask({ led_on: on.value, level: draft.value / 100 })
}

// The light changed: the switch and the slider show it, once nothing they asked for waits.
watch(
  () => ledOn.state.value?.value,
  () => {
    if (!sending) askedOn.value = undefined
  },
)
watch(
  () => lit.value?.level,
  () => {
    if (timer === undefined && !sending) draft.value = undefined
  },
)
onBeforeUnmount(() => clearTimeout(timer))
</script>

<template>
  <p v-if="thing === undefined" class="said">This microscope has no light to control.</p>
  <div v-else class="light">
    <Field label="On">
      <Switch :model-value="on" @update:model-value="turn" />
    </Field>
    <Field v-if="led?.dimmable" label="Level">
      <div class="level">
        <Slider
          :model-value="percent"
          :max="100"
          :text="`${percent} %`"
          @update:model-value="slid"
          @change="level"
        />
        <span class="percent" aria-hidden="true">{{ percent }} %</span>
      </div>
    </Field>
    <Notice v-if="failure" tone="danger" :title="failure.title" live>{{ failure.message }}</Notice>
  </div>
</template>

<style scoped>
.said {
  margin: 0;
  color: var(--text-muted);
}

.light {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.level {
  display: flex;
  gap: var(--space-2);
  align-items: center;
}

.level > :first-child {
  flex: 1;
  min-inline-size: 0;
}

.percent {
  min-inline-size: 3.5em;
  text-align: end;
  font-variant-numeric: tabular-nums;
}
</style>
