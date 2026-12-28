<script setup lang="ts">
// The stage (P1.26), after microscope's PositionSection.vue: where it is, kept up as it moves, and
// what it is doing, in a line that is always there; the D-pad, whose presses jog it; fields to
// send it somewhere, filled in with where it is once that is known and after each move or home
// set; Move, which becomes Stop while a move runs; Set home, which makes where it is the origin;
// and Move home, once the reader confirms it. A stage in alarm says so, and homes once the reader
// confirms that too; one whose capabilities say it can't home is unlocked where it stands instead,
// through the same `home`, once the reader has confirmed that its position may be off (P2.28).
// What failed is said in a notice: a jog's until the next runs, a move's until the next is asked
// for.
import { computed, nextTick, reactive, ref, shallowRef, useTemplateRef, watch } from 'vue'
import {
  ApiError,
  messageOf,
  useProperty,
  useThing,
  useThingsStore,
  type Invocation,
} from '../../api'
import Button from '../../ui/Button.vue'
import Dialog from '../../ui/Dialog.vue'
import DirectionPad from '../../ui/DirectionPad.vue'
import Field from '../../ui/Field.vue'
import Notice from '../../ui/Notice.vue'
import NumberField from '../../ui/NumberField.vue'
import { doing, formatUm, isPosition, type StageState } from './position'
import { AXES, type Axis } from './preferences'
import type { StageJog } from './useJog'

const props = defineProps<{ jog: StageJog }>()

/** What each confirmation asks, and what it does. */
const QUESTIONS = {
  origin: {
    title: 'Move to (0, 0, 0)?',
    description: 'Remove your sample first: the stage may travel far.',
    confirm: 'Move home',
  },
  home: {
    title: 'Home the stage?',
    description: 'It travels to its limits to find where it is: remove your sample first.',
    confirm: 'Home',
  },
  unlock: {
    title: 'Unlock the stage?',
    description:
      'It stays where it is, but the position it shows may be off: it can’t home to find its place again.',
    confirm: 'Unlock',
  },
} as const

const stage = useThing('stage')
const things = useThingsStore()
const live = computed(() => things.thing('stage'))
const followedPosition = useProperty('stage', 'position')
const followedState = useProperty('stage', 'state')

const position = computed(() => {
  const state = followedPosition.state.value
  return state?.known === true && isPosition(state.value) ? state.value : undefined
})
const stageState = computed(() => followedState.state.value?.value as StageState | undefined)

// What the stage can do, read once it is known: whether it homes.
watch(
  live,
  (found) => {
    if (found?.readable('capabilities') === true) void found.read('capabilities')
  },
  { immediate: true },
)
/**
 * Whether the stage homes: unless its capabilities, once read, give no home. Until then it is
 * taken to, as one that does travels, and its confirmation says to remove the sample first.
 */
const homes = computed(() => {
  const capabilities = live.value?.properties.capabilities?.value
  const told = typeof capabilities === 'object' && capabilities !== null && 'home' in capabilities
  return !(told && capabilities.home === null)
})
// A jog on its way, a stop too, is the stage moving yet, though it is still for a moment.
const status = computed(() =>
  doing(stageState.value, props.jog.holding.value || props.jog.sending.value),
)

/** Where to move to, µm: NaN where nothing is typed. */
const target = reactive<Record<Axis, number>>({ x: NaN, y: NaN, z: NaN })

/** Fills the fields in with where the stage is. */
function fill(): void {
  const at = position.value
  if (at === undefined) return
  for (const axis of AXES) target[axis] = at[axis]
}
let filled = false
watch(
  position,
  (at) => {
    if (filled || at === undefined) return
    filled = true
    fill()
  },
  { immediate: true },
)

/** Reads where the stage is, and fills the fields in with it. */
async function refresh(): Promise<void> {
  await live.value?.read('position')
  fill()
}

/** A move asked for, until its invocation has started: then the invocation, until it ends. */
const starting = ref(false)
const running = shallowRef<Invocation>()
/** A move asked for, or running: Move is Stop meanwhile. */
const moving = computed(() => starting.value || running.value !== undefined)
const setting = ref(false)
const busy = computed(() => moving.value || setting.value)
const problem = shallowRef<{ title: string; message: string }>()
/** Whether the reader asked for the move to stop: its cancel isn't a failure. */
let stopping = false

function say(title: string, error: unknown): void {
  const locked = error instanceof ApiError && error.kind === 'busy'
  problem.value = { title: locked ? 'The microscope is busy' : title, message: messageOf(error) }
}

/** Starts a move, and follows it to its end; then the fields show where it stopped. */
async function follow(failed: string, start: () => Promise<Invocation> | undefined): Promise<void> {
  if (busy.value) return
  problem.value = undefined
  starting.value = true
  try {
    const invocation = await start()
    if (invocation === undefined) return
    running.value = invocation
    starting.value = false
    // Stop was pressed as it started.
    if (stopping) void cancel(invocation)
    await invocation.output()
  } catch (error) {
    if (!(stopping && error instanceof ApiError && error.kind === 'cancelled')) say(failed, error)
  } finally {
    starting.value = false
    running.value = undefined
    stopping = false
    await refresh()
  }
}

const fields = useTemplateRef<HTMLFieldSetElement>('fields')

/** Moves to where the fields say: once what was typed is read, and if none refuses it. */
async function move(): Promise<void> {
  await nextTick()
  if (fields.value?.querySelector('[aria-invalid="true"]') != null) return
  const given = (axis: Axis) => (Number.isNaN(target[axis]) ? null : target[axis])
  const to = { x: given('x'), y: given('y'), z: given('z') }
  if (to.x === null && to.y === null && to.z === null) return
  await follow('The stage didn’t move', () => stage.value?.invoke('move_absolute', to))
}

/** Enter in a field moves. */
function entered(event: KeyboardEvent): void {
  if (event.target instanceof HTMLInputElement && !moving.value) void move()
}

/** Stops the move: at once, or as soon as it has started. */
function stop(): void {
  if (!moving.value || stopping) return
  stopping = true
  if (running.value !== undefined) void cancel(running.value)
}

async function cancel(invocation: Invocation): Promise<void> {
  try {
    await invocation.cancel()
  } catch (error) {
    stopping = false
    say('The stage didn’t stop', error)
  }
}

/** Move, or Stop while a move runs: one button, which keeps the focus as it changes. */
function moveOrStop(): void {
  if (moving.value) stop()
  else void move()
}

async function setHome(): Promise<void> {
  if (busy.value) return
  problem.value = undefined
  setting.value = true
  try {
    await stage.value?.run('set_zero_position')
  } catch (error) {
    say('Home couldn’t be set', error)
  } finally {
    setting.value = false
    await refresh()
  }
}

/** The confirmation open: before moving home, or homing. */
const asking = ref<keyof typeof QUESTIONS>()
const question = computed(() => QUESTIONS[asking.value ?? 'origin'])
const open = computed({
  get: () => asking.value !== undefined,
  set: (now) => {
    if (!now) asking.value = undefined
  },
})

function confirmed(): void {
  const asked = asking.value
  asking.value = undefined
  if (asked === 'origin') {
    void follow('The stage didn’t move home', () => stage.value?.invoke('move_to_origin'))
  } else if (asked === 'home') {
    void follow('The stage didn’t home', () => stage.value?.invoke('home'))
  } else if (asked === 'unlock') {
    // A stage that can't home leaves alarm through `home` too, where it stands.
    void follow('The stage didn’t unlock', () => stage.value?.invoke('home'))
  }
}
</script>

<template>
  <div class="stage">
    <div class="now">
      <p class="where">
        <template v-if="position">
          <span v-for="axis in AXES" :key="axis" class="axis" :data-axis="axis"
            ><span class="name">{{ axis }}</span> {{ formatUm(position[axis]) }}</span
          >
          <span class="unit">µm</span>
        </template>
        <template v-else>Position unknown</template>
      </p>
      <!-- Always there, so that nothing moves as the stage starts and stops. -->
      <p class="doing" role="status">{{ status }}</p>
    </div>

    <Notice v-if="stageState === 'alarm'" tone="warning" title="The stage is in alarm">
      <template v-if="homes">
        <p>It may have lost its place: home it before moving it again.</p>
        <Button
          class="way-out"
          label="Home the stage"
          :disabled="!stage || busy"
          @click="asking = 'home'"
        />
      </template>
      <template v-else>
        <p>
          It may have lost its place, and it can’t home: unlock it to move it again from where it
          stands.
        </p>
        <Button
          class="way-out"
          label="Unlock the stage"
          :disabled="!stage || busy"
          @click="asking = 'unlock'"
        />
      </template>
    </Notice>

    <DirectionPad class="pad" :disabled="!stage" @press="jog.press" @release="jog.release" />
    <Notice v-if="jog.failure.value" tone="danger" title="The stage didn’t jog" live>
      {{ jog.failure.value }}
    </Notice>

    <fieldset ref="fields" class="target" @keydown.enter="entered">
      <legend>Move to</legend>
      <div class="axes">
        <Field v-for="axis in AXES" :key="axis" :label="axis">
          <NumberField v-model="target[axis]" unit="µm" :disabled="!stage" />
        </Field>
      </div>
      <Button
        class="fill"
        kind="bare"
        label="Fill in where it is"
        :disabled="!position"
        @click="fill"
      />
    </fieldset>
    <div class="moves">
      <Button
        :kind="moving ? 'danger' : 'primary'"
        :label="moving ? 'Stop' : 'Move'"
        :disabled="!stage || setting"
        @click="moveOrStop"
      />
      <Button label="Set home" :disabled="!stage || busy" @click="setHome" />
      <Button label="Move home" :disabled="!stage || busy" @click="asking = 'origin'" />
    </div>
    <Notice
      v-if="problem"
      tone="danger"
      :title="problem.title"
      live
      dismissible
      @dismiss="problem = undefined"
    >
      {{ problem.message }}
    </Notice>

    <Dialog v-model:open="open" :title="question.title" :description="question.description">
      <template #buttons>
        <Button label="Cancel" @click="open = false" />
        <Button kind="primary" :label="question.confirm" @click="confirmed" />
      </template>
    </Dialog>
  </div>
</template>

<style scoped>
.stage {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.now {
  display: flex;
  gap: var(--space-2);
  align-items: baseline;
  justify-content: space-between;
  min-block-size: calc(var(--font-size-body) * var(--line-height));
  font-variant-numeric: tabular-nums;
}

.where,
.doing {
  margin: 0;
}

.where {
  display: flex;
  flex-wrap: wrap;
  gap: 0 var(--space-2);
}

.name,
.unit {
  color: var(--text-muted);
}

.doing {
  color: var(--accent-text);
}

.way-out {
  margin-block-start: var(--space-2);
}

.pad {
  align-self: center;
}

.target {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  margin: 0;
  padding: 0;
  border: 0;
  min-inline-size: 0;
}

.target legend {
  padding: 0;
  margin-block-end: var(--space-2);
  font-weight: var(--weight-semibold);
}

.axes {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: var(--space-2);
}

.fill {
  align-self: flex-start;
}

.moves {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
}
</style>
