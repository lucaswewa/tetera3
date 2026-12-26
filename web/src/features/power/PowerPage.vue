<script setup lang="ts">
// The Power tab (P2.18), after Tetera's `web/src/features/power/PowerTab.vue` at `407aeb6`:
// restart Tetera's service, reboot the PC or shut it down, over P2.16's `power` Thing. Each action
// says what it does and the commands it runs; a press asks the service for it, and a dialog shows
// the commands, whether it is a dry run, and the seconds left to confirm, after which it can't be:
// nothing runs until it is confirmed. What an action came to shows under it: its outcome, or its
// refusal in the service's words. A hardware job queued or running refuses an action, naming the
// job, and *Force it* asks past. A dry run is asked here, or made of every action by the service.
// A restart confirmed is followed until the service is back (`restart.ts`).
//
// The actions are read as the tab opens, and again once the connection is back. No button is
// disabled while an action is under way, as a button disabled under the focus drops it: a press
// of an action under way is let be instead, so one press asks once.
import {
  computed,
  onScopeDispose,
  ref,
  shallowRef,
  useId,
  watch,
  type ComponentPublicInstance,
} from 'vue'
import { messageOf, useConnectionStore, useThing } from '../../api'
import Button from '../../ui/Button.vue'
import Dialog from '../../ui/Dialog.vue'
import Field from '../../ui/Field.vue'
import Notice from '../../ui/Notice.vue'
import Switch from '../../ui/Switch.vue'
import {
  RESTARTS,
  WORDS,
  askPower,
  confirmPower,
  done,
  readActions,
  refusal,
  said,
  secondsLeft,
  sentenceOf,
  wentAway,
  type End,
  type PowerAction,
  type PowerActions,
  type PowerRequest,
} from './power'
import { restartSaid, useRestart } from './restart'

const connection = useConnectionStore()
const power = useThing('power')
const restart = useRestart()
const id = useId()

const actions = shallowRef<PowerActions>()
const unread = ref<string>()
/** Whether the service is known to offer no power actions. */
const missing = computed(() => connection.descriptions !== undefined && power.value === undefined)

let gone = false
/** Each read, counted: the newest wins, whatever order the answers come in. */
let reads = 0
async function read(): Promise<void> {
  const thing = power.value
  if (thing === undefined) return
  const mine = ++reads
  const stale = () => gone || mine !== reads
  try {
    const value = readActions(await thing.read('actions'))
    if (stale()) return
    if (value === undefined) {
      unread.value = 'the service said something that isn’t its power actions'
      return
    }
    actions.value = value
    unread.value = undefined
  } catch (error) {
    if (!stale()) unread.value = messageOf(error)
  }
}

// Read as the tab opens, and again once the connection is back: the service may have restarted.
watch(
  () => connection.state === 'connected' && power.value !== undefined,
  (ready) => {
    if (ready) void read()
  },
  { immediate: true },
)

/** A dry run asked of each action, while the service doesn't make every one a dry run. */
const dryRun = ref(false)

/** What each action last came to. */
const ends = shallowRef<Partial<Record<PowerAction, End>>>({})
/** The action whose request is on its way: one at a time, as one dialog asks to confirm it. */
const requesting = ref<PowerAction>()
/** The actions whose confirmation is on its way. */
const confirming = shallowRef<ReadonlySet<PowerAction>>(new Set())

function ended(action: PowerAction, end: End | undefined): void {
  const others = { ...ends.value }
  delete others[action]
  ends.value = end === undefined ? others : { ...others, [action]: end }
}
const outcomeOf = (action: PowerAction) => {
  const end = ends.value[action]
  return end !== undefined && 'outcome' in end ? end.outcome : undefined
}
const goneOf = (action: PowerAction) => {
  const end = ends.value[action]
  return end !== undefined && 'gone' in end
}
const refusedOf = (action: PowerAction) => {
  const end = ends.value[action]
  return end !== undefined && 'refused' in end ? end : undefined
}
/** What the restart followed says, under the action that restarts, once it was confirmed. */
const restartWords = (action: PowerAction) => {
  const followed = restart.restart.value
  if (followed === undefined || !RESTARTS.includes(action)) return undefined
  const outcome = outcomeOf(action)
  const sent = goneOf(action) || (outcome !== undefined && !outcome.dry_run)
  return sent ? restartSaid(followed) : undefined
}

/** The request the dialog asks to confirm: when it was asked, whether it was forced, and, for a
 * restart, when the service's run had started. */
interface Asked {
  readonly request: PowerRequest
  readonly at: number
  readonly forced: boolean
  readonly before: Promise<string | undefined>
}
const asking = shallowRef<Asked>()
const open = ref(false)

// The seconds left, counted while the dialog is open.
const now = ref(0)
let ticking: ReturnType<typeof setInterval> | undefined
const stopTicking = () => {
  clearInterval(ticking)
  ticking = undefined
}
watch(open, (isOpen) => {
  if (!isOpen) stopTicking()
})
onScopeDispose(() => {
  gone = true
  stopTicking()
})
/** The seconds left to confirm the request asked, by the time the service gives. */
const left = computed(() => {
  const asked = asking.value
  const within = actions.value?.confirm_within_s
  return asked === undefined || within === undefined ? 0 : secondsLeft(asked.at, within, now.value)
})
const leftSaid = computed(() =>
  left.value === 0
    ? 'The time to confirm is up: cancel, and ask again.'
    : `Confirm within ${left.value} ${left.value === 1 ? 'second' : 'seconds'}.`,
)

/** Asks the service for `action`, forced if `force`, and opens the dialog to confirm it. */
async function ask(action: PowerAction, force = false): Promise<void> {
  const thing = power.value
  if (thing === undefined || requesting.value !== undefined || confirming.value.has(action)) return
  requesting.value = action
  ended(action, undefined)
  // Counted from before it is sent, so that the time left is never more than the service's.
  const at = performance.now()
  try {
    const request = await askPower(thing, action, { dryRun: dryRun.value, force })
    if (gone) return
    const restarts = !request.dry_run && RESTARTS.includes(request.action)
    asking.value = {
      request,
      at,
      forced: force,
      before: restarts ? restart.started() : Promise.resolve(undefined),
    }
    now.value = performance.now()
    stopTicking()
    ticking = setInterval(() => (now.value = performance.now()), 1_000)
    open.value = true
  } catch (error) {
    if (!gone) ended(action, refusal(error))
  } finally {
    requesting.value = undefined
  }
}

/** Confirms the request the dialog showed, closing it. */
async function confirm(): Promise<void> {
  const asked = asking.value
  const thing = power.value
  open.value = false
  if (asked === undefined || thing === undefined) return
  const { request } = asked
  const action = request.action
  if (confirming.value.has(action)) return
  confirming.value = new Set([...confirming.value, action])
  const restarts = !request.dry_run && RESTARTS.includes(action)
  const up = connection.state === 'connected'
  let settled = false
  /** Ends the confirmation, once: its answer, or the service gone before it, as it restarts. */
  const settle = (end: End) => {
    if (settled || gone) return
    settled = true
    const others = new Set(confirming.value)
    others.delete(action)
    confirming.value = others
    ended(action, end)
  }
  let unwatch: (() => void) | undefined
  try {
    if (restarts) {
      restart.follow(await asked.before)
      // The service may go before it answers, as it restarts: then the restart is under way.
      unwatch = watch(
        () => connection.state !== 'connected',
        (away) => {
          if (away) settle({ gone: true })
        },
      )
    }
    settle({ outcome: await confirmPower(thing, request) })
  } catch (error) {
    if (restarts && up && wentAway(error)) settle({ gone: true })
    else {
      if (restarts && !settled) restart.stop()
      settle(refusal(error))
    }
  } finally {
    unwatch?.()
  }
}

/** Each action's button, which *Force it* gives the focus to, as its refusal goes. */
const askButtons = new Map<PowerAction, HTMLElement>()
function keep(action: PowerAction, button: Element | ComponentPublicInstance | null): void {
  const element = button instanceof Element ? button : (button?.$el as unknown)
  if (element instanceof HTMLElement) askButtons.set(action, element)
  else askButtons.delete(action)
}

/** Asks for `action` past the hardware jobs that refused it: the focus goes to its button first,
 * as its refusal, and *Force it* in it, go, and the dialog gives it back there. */
function force(action: PowerAction): void {
  askButtons.get(action)?.focus()
  void ask(action, true)
}

/** Whether `action` shuts the PC down, or reboots it: a danger, unlike a restart. */
const shuts = (action: PowerAction) => action === 'reboot' || action === 'shutdown'
</script>

<template>
  <section class="power" :aria-labelledby="id">
    <h1 :id="id" class="title">Power</h1>
    <p class="about">
      Restart Tetera’s service, reboot the PC or shut it down. Each asks you to confirm, and runs
      nothing until you do. While a hardware job is queued or running, an action is refused, unless
      you force it.
    </p>
    <Notice v-if="missing" tone="warning" title="The service offers no power actions">
      It has no <code>power</code> Thing, so nothing can be restarted or shut down from here.
    </Notice>
    <template v-else>
      <Notice
        v-if="unread !== undefined"
        tone="danger"
        title="The power actions couldn’t be read"
        live
      >
        <p>{{ sentenceOf(unread) }}</p>
        <Button label="Try again" @click="read()" />
      </Notice>
      <p v-else-if="actions === undefined" class="reading" role="status">Reading the actions…</p>

      <template v-if="actions !== undefined">
        <Notice
          v-if="actions.dry_run"
          tone="info"
          title="Every action here is a dry run"
          data-dry-server
        >
          The service’s configuration says so: it logs the commands an action would run, and runs
          none.
        </Notice>
        <div v-else class="dry-run-choice">
          <Field
            label="As a dry run"
            hint="The service logs the commands an action would run, and runs none."
          >
            <Switch v-model="dryRun" />
          </Field>
        </div>

        <ul class="actions">
          <li
            v-for="one in actions.actions"
            :key="one.action"
            class="action"
            :data-action="one.action"
            :aria-labelledby="`${id}-${one.action}`"
          >
            <h2 :id="`${id}-${one.action}`" class="heading">{{ WORDS[one.action].name }}</h2>
            <p>{{ sentenceOf(one.what) }}</p>
            <p class="runs">It runs:</p>
            <ul class="commands">
              <li v-for="command in one.commands" :key="command">
                <code>{{ command }}</code>
              </li>
            </ul>
            <p
              v-if="one.unavailable != null"
              :id="`${id}-${one.action}-why`"
              class="unavailable"
              data-unavailable
            >
              Unavailable here. {{ sentenceOf(one.unavailable) }}
            </p>
            <div class="ask">
              <Button
                :ref="(button) => keep(one.action, button)"
                :label="WORDS[one.action].ask"
                :kind="shuts(one.action) ? 'danger' : 'primary'"
                :disabled="one.unavailable != null"
                :aria-describedby="one.unavailable != null ? `${id}-${one.action}-why` : undefined"
                data-ask
                @click="ask(one.action)"
              />
            </div>
            <div class="end" role="status" :data-end="one.action">
              <p v-if="requesting === one.action" data-under-way>Asking…</p>
              <p v-else-if="confirming.has(one.action)" data-under-way>Confirming…</p>
              <template v-else-if="outcomeOf(one.action) !== undefined">
                <p data-outcome>{{ done(one.action, outcomeOf(one.action)!) }}</p>
                <pre v-for="(line, at) in said(outcomeOf(one.action)!)" :key="at">{{ line }}</pre>
              </template>
              <p v-else-if="goneOf(one.action)" data-outcome>
                Sent: the service went before it answered, as it restarts.
              </p>
              <p v-if="restartWords(one.action) !== undefined" data-restart>
                {{ restartWords(one.action) }}
              </p>
            </div>
            <Notice
              v-if="refusedOf(one.action) !== undefined"
              tone="danger"
              :title="
                refusedOf(one.action)!.forJob
                  ? 'Refused while a hardware job is under way'
                  : `${WORDS[one.action].name}: not done`
              "
              live
              data-refused
            >
              <p>{{ sentenceOf(refusedOf(one.action)!.refused) }}</p>
              <Button
                v-if="refusedOf(one.action)!.forJob"
                label="Force it"
                kind="danger"
                data-force
                @click="force(one.action)"
              />
            </Notice>
          </li>
        </ul>
      </template>
    </template>

    <Dialog
      v-model:open="open"
      :title="asking === undefined ? '' : WORDS[asking.request.action].question"
      description="Nothing runs until you confirm."
    >
      <div v-if="asking !== undefined" class="asked">
        <p v-if="asking.request.dry_run" class="dry-run" data-dry-run>
          A dry run: the service logs the commands, and runs none.
        </p>
        <p v-if="asking.forced" class="forced" data-forced>
          Forced: it runs although a hardware job is queued or running.
        </p>
        <p>It runs:</p>
        <ul class="commands">
          <li v-for="command in asking.request.commands" :key="command">
            <code>{{ command }}</code>
          </li>
        </ul>
        <p class="left" data-left>{{ leftSaid }}</p>
        <p class="visually-hidden" role="status">
          {{ left === 0 ? 'The time to confirm is up.' : '' }}
        </p>
      </div>
      <template #buttons>
        <Button label="Cancel" @click="open = false" />
        <Button
          :label="asking === undefined ? 'Confirm' : WORDS[asking.request.action].confirm"
          kind="danger"
          :disabled="left === 0"
          data-confirm
          @click="confirm()"
        />
      </template>
    </Dialog>
  </section>
</template>

<style scoped>
.power {
  display: flex;
  flex-direction: column;
  gap: var(--space-4);
  max-inline-size: 52rem;
  padding: var(--space-6);
}

.title {
  margin: 0;
  font-size: var(--font-size-page);
  font-weight: var(--weight-semibold);
}

p {
  margin: 0;
}

.about,
.reading,
.runs {
  color: var(--text-muted);
}

.about {
  max-inline-size: 40rem;
}

.dry-run-choice {
  max-inline-size: 40rem;
}

.actions {
  display: grid;
  gap: var(--space-4);
  margin: 0;
  padding: 0;
  list-style: none;
}

.action {
  display: grid;
  gap: var(--space-2);
  padding: var(--space-4);
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-raised);
  background: var(--surface-raised);
}

.heading {
  margin: 0;
  font-size: var(--font-size-title);
  font-weight: var(--weight-semibold);
}

.commands {
  display: grid;
  gap: var(--space-1);
  margin: 0;
  padding-inline-start: var(--space-6);
}

code {
  font-family: Consolas, ui-monospace, monospace;
  font-size: var(--font-size-small);
  overflow-wrap: anywhere;
}

.unavailable {
  color: var(--text-muted);
}

.ask {
  display: flex;
  padding-block-start: var(--space-1);
}

.end {
  display: grid;
  gap: var(--space-1);
}

pre {
  margin: 0;
  white-space: pre-wrap;
  font: inherit;
  color: var(--text-muted);
}

.asked {
  display: grid;
  gap: var(--space-2);
}

.dry-run,
.forced {
  font-weight: var(--weight-semibold);
}

.left {
  font-variant-numeric: tabular-nums;
}
</style>
