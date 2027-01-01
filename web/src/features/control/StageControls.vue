<script setup lang="ts">
// The stage (P1.26), after microscope's PositionSection.vue: where it is, kept up as it moves, and
// what it is doing, in a line that is always there; the D-pad, whose presses jog it; fields to
// send it somewhere, each following the stage as it moves, however it moves, until it is typed in,
// and all filled in again after each move or home set (P3.10); Move, which becomes Stop while a
// move runs; Set home, which makes where it is the origin; and Move home, once the reader confirms
// it. A stage in alarm says so, and homes once the reader confirms that too; one whose
// capabilities say it can't home is unlocked where it stands instead, through the same `home`,
// once the reader has confirmed that its position may be off (P2.28). The alarm's buttons take no
// press while the stage is busy, but keep the focus; and as the alarm ends, the focus in its
// notice goes on to Move, which stays (P3.10). Enter in a field moves, as Move does, and hands the
// focus on to Move, as a click on it leaves it there, so that the tab's keys act again rather than
// being typed into the field (P4.12). What failed is said in a notice: a jog's until the next
// runs, a move's until the next is asked for.
import {
  computed,
  nextTick,
  reactive,
  ref,
  shallowRef,
  useTemplateRef,
  watch,
  type ComponentPublicInstance,
} from 'vue'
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
/** The fields typed in since they were filled in: they keep what was typed as the stage moves. */
const typed = reactive<Record<Axis, boolean>>({ x: false, y: false, z: false })
/** The field with the focus, which isn't changed under the reader's hands. */
const editing = ref<Axis>()

/** Fills the fields in with where the stage is, and forgets what was typed. */
function fill(): void {
  const at = position.value
  if (at === undefined) return
  for (const axis of AXES) {
    target[axis] = at[axis]
    typed[axis] = false
  }
}

/** Fills in the fields that follow the stage: each not typed in, nor being. */
function follow(): void {
  const at = position.value
  if (at === undefined) return
  for (const axis of AXES) {
    if (!typed[axis] && editing.value !== axis) target[axis] = at[axis]
  }
}
watch(position, follow, { immediate: true })

/** What the reader typed in the field for `axis`, once it is read. */
function typedIn(axis: Axis, value: number): void {
  target[axis] = value
  typed[axis] = true
}

/** The field for `axis` left: one not typed in follows the stage again from where it is now. */
function left(axis: Axis): void {
  if (editing.value === axis) editing.value = undefined
  follow()
}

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
async function followMove(
  failed: string,
  start: () => Promise<Invocation> | undefined,
): Promise<void> {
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
const moveButton = useTemplateRef<ComponentPublicInstance>('moveButton')

/** Where a move goes, µm: null along an axis it leaves where it is. */
type Target = Record<Axis, number | null>

/**
 * Where the fields ask the stage to move, once what was typed is read: none where a field
 * refuses what is typed, or none is filled in.
 */
async function asked(): Promise<Target | undefined> {
  await nextTick()
  if (fields.value?.querySelector('[aria-invalid="true"]') != null) return undefined
  const given = (axis: Axis) => (Number.isNaN(target[axis]) ? null : target[axis])
  const to = { x: given('x'), y: given('y'), z: given('z') }
  return to.x === null && to.y === null && to.z === null ? undefined : to
}

/** Moves to `to`, and follows the move. */
async function moveTo(to: Target): Promise<void> {
  await followMove('The stage didn’t move', () => stage.value?.invoke('move_absolute', to))
}

/** Moves to where the fields say: once what was typed is read, and if none refuses it. */
async function move(): Promise<void> {
  const to = await asked()
  if (to !== undefined) await moveTo(to)
}

/** Gives Move the focus, as a click on it leaves it: Stop while the stage moves. */
function focusMove(): void {
  const button: unknown = moveButton.value?.$el
  if (button instanceof HTMLElement) button.focus()
}

/**
 * Enter in a field moves, as Move does, and the focus goes on to Move: the tab's keys act again,
 * where in the field they would be typed into it. A field that refuses what is typed keeps the
 * focus, to be typed in again, and nothing moves. The Enter is the field's alone: the browser
 * would press the button it gives the focus to with it, Move become Stop by then, which would
 * stop the move it began.
 */
async function entered(event: KeyboardEvent): Promise<void> {
  if (!(event.target instanceof HTMLInputElement) || moving.value) return
  event.preventDefault()
  const to = await asked()
  if (to === undefined) return
  focusMove()
  await moveTo(to)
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
    void followMove('The stage didn’t move home', () => stage.value?.invoke('move_to_origin'))
  } else if (asked === 'home') {
    void followMove('The stage didn’t home', () => stage.value?.invoke('home'))
  } else if (asked === 'unlock') {
    // A stage that can't home leaves alarm through `home` too, where it stands.
    void followMove('The stage didn’t unlock', () => stage.value?.invoke('home'))
  }
}

/** Asks to home or unlock the stage in alarm: not while it is busy. */
function askOut(question: 'home' | 'unlock'): void {
  if (!busy.value) asking.value = question
}

const alarm = useTemplateRef<ComponentPublicInstance>('alarm')
// As the alarm ends, its notice goes, and with it the focus that was in it, or in the dialog it
// opened, which has nothing to ask now: the focus goes on to Move, or Stop while the stage homes.
watch(
  () => stageState.value === 'alarm',
  (inAlarm, was) => {
    if (inAlarm || !was) return
    const notice: unknown = alarm.value?.$el
    const held = notice instanceof Element && notice.contains(document.activeElement)
    const askedOut = asking.value === 'home' || asking.value === 'unlock'
    if (askedOut) asking.value = undefined
    if (!held && !askedOut) return
    void nextTick(focusMove)
  },
  { flush: 'pre' },
)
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

    <Notice v-if="stageState === 'alarm'" ref="alarm" tone="warning" title="The stage is in alarm">
      <template v-if="homes">
        <p>It may have lost its place: home it before moving it again.</p>
        <Button
          class="way-out"
          label="Home the stage"
          :disabled="!stage"
          :aria-disabled="busy ? 'true' : undefined"
          @click="askOut('home')"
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
          :disabled="!stage"
          :aria-disabled="busy ? 'true' : undefined"
          @click="askOut('unlock')"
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
          <NumberField
            :model-value="target[axis]"
            unit="µm"
            :disabled="!stage"
            @update:model-value="typedIn(axis, $event)"
            @focusin="editing = axis"
            @focusout="left(axis)"
          />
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
        ref="moveButton"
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

/* Busy: as a button that is disabled looks, though it keeps the focus. */
.stage .way-out[aria-disabled='true'],
.stage .way-out[aria-disabled='true']:hover,
.stage .way-out[aria-disabled='true']:active {
  border-color: var(--line-hairline);
  background: var(--surface-pane);
  color: var(--text-muted);
  cursor: not-allowed;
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
