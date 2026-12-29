<script setup lang="ts">
// Settings › Stage's measurements (P3.12), after microscope's `web/src/settings/StageMeasure.vue`:
// the range of motion, measured from the image, and recentring on it, then, with the user's
// word, the zero set there; and the backlash, measured, then applied as the stage's compensation
// with the user's word (P3.05, ADR-0044). Each asks first, and shows its progress with the live
// image. What was measured is the record `calibration.stage`'s: an end found at a limit, the
// stage's travel or the search's bound, is said to be one, not the stage's end; positions are
// as the stage counted when they were measured, as the `stage` Thing serves its travel in the
// stage's own frame, not the zero set since; and a record measured on another stage is stale.
// Which way z counts is Settings › Stage's own switch.
import { computed, ref } from 'vue'
import { ApiError, consume, messageOf, useConnectionStore } from '../../api'
import Button from '../../ui/Button.vue'
import Dialog from '../../ui/Dialog.vue'
import Notice, { type Tone } from '../../ui/Notice.vue'
import { STAGE_RECORD, type AxisRange, type StageCalibration } from './records'
import RecordState from './RecordState.vue'
import {
  PLANE,
  STAGE,
  applied,
  backlashStepsOf,
  compensation,
  focusWords,
  foundWords,
  stageNow,
  stageStaleWords,
  type PlaneAxis,
} from './stage'
import { useFollowed, useRecord, useServed } from './use'
import WorkflowRun from './WorkflowRun.vue'
import { formatTime, micrometres, steps, why } from './words'

const connection = useConnectionStore()
const { kept, read } = useRecord(STAGE_RECORD)
const served = useServed(STAGE)
const capabilities = useFollowed(STAGE, 'capabilities')
const inverted = useFollowed(STAGE, 'axis_inverted')
const backlashSteps = useFollowed(STAGE, 'backlash_steps')

const record = computed<StageCalibration | undefined>(() =>
  kept.value.state === 'kept' ? kept.value.record : undefined,
)
const now = computed(() => stageNow(capabilities.value.value))
const stale = computed(() =>
  record.value === undefined || now.value === undefined
    ? undefined
    : stageStaleWords(record.value.stage, now.value),
)
const range = computed(() => record.value?.range ?? undefined)
const backlash = computed(() => record.value?.backlash ?? undefined)
const compensating = computed(() => backlashStepsOf(backlashSteps.value.value))

/** The axes counted the other way now than when the range was measured. */
const turned = computed(() => {
  const r = range.value
  const value = inverted.value.value as Partial<Record<PlaneAxis, boolean>> | undefined
  if (r === undefined || typeof value !== 'object' || value === null) return []
  return PLANE.filter((axis) => (value[axis] === true) !== r.framing[axis].inverted)
})

/** The range along `axis`, as a sentence says it. */
function rangeWords(axis: PlaneAxis, along: AxisRange): string {
  const end = (at: number, found: Parameters<typeof foundWords>[0]) =>
    `${micrometres(at)}, ${foundWords(found)}`
  return `${axis}: ${micrometres(along.travel_um)}, ${steps(along.travel_steps)}, from ${end(along.min.at_um, along.min.found)}, to ${end(along.max.at_um, along.max.found)}; its middle at ${micrometres(along.middle_um)}.`
}

const RANGE_ABOUT =
  'Measure how far the stage moves? It drives x and y to both ends of their travel from where the stage stands, watching the image, within its bound: it can take several minutes, the microscope busy meanwhile.'

const recentreAbout = computed(() =>
  range.value === undefined || stale.value !== undefined
    ? 'Move the stage to the middle of its range? None is measured for this stage, so it is measured first, which can take several minutes.'
    : 'Move the stage to the middle of its measured range?',
)

const BACKLASH_ABOUT =
  'Measure how much motion x and y lose as they turn back? It moves each to and fro, watching the image, with the stage’s compensation off, and puts it back after: a minute or so.'

// The zero, after recentring, with the user's word.
const zeroing = ref(false)
const settingZero = ref(false)
const said = ref<{ tone: Tone; title: string; text?: string }>()

function recentred(job: unknown): void {
  void read()
  if (job !== undefined && connection.descriptions?.[STAGE] !== undefined) zeroing.value = true
}

async function setZero(): Promise<void> {
  const td = connection.descriptions?.[STAGE]
  zeroing.value = false
  if (td === undefined) return
  settingZero.value = true
  said.value = undefined
  try {
    await consume(connection.client, STAGE, td).run('set_zero_position', {})
    said.value = {
      tone: 'success',
      title: 'The zero is set',
      text: 'Positions count from the middle of the range now, until the server starts again.',
    }
  } catch (e) {
    const locked = e instanceof ApiError && e.kind === 'busy'
    said.value = {
      tone: locked ? 'warning' : 'danger',
      title: locked ? 'The microscope is busy' : 'Couldn’t set the zero',
      text: why(messageOf(e)),
    }
  } finally {
    settingZero.value = false
  }
}

// The backlash's compensation, with the user's word.
const applying = ref(false)
const writing = ref(false)
const appliedSaid = ref<{ tone: Tone; title: string; text?: string }>()

const toApply = computed(() => {
  const measured = backlash.value
  const now = compensating.value
  return measured === undefined || now === undefined ? undefined : compensation(measured, now)
})

const applyBlocked = computed(() => {
  if (backlash.value === undefined) return 'Measure it first.'
  if (stale.value !== undefined) return 'Measure it again first: it was measured on another stage.'
  if (compensating.value === undefined) return 'The stage’s compensation can’t be read.'
  return undefined
})

async function apply(): Promise<void> {
  const value = toApply.value
  applying.value = false
  if (value === undefined) return
  writing.value = true
  appliedSaid.value = undefined
  try {
    const took = await backlashSteps.write(value)
    appliedSaid.value = took
      ? {
          tone: 'success',
          title: 'The backlash is compensated',
          text: `The stage goes ${steps(Math.abs(value.x))} past its targets along x, and ${steps(Math.abs(value.y))} along y.`,
        }
      : {
          tone: 'danger',
          title: 'The stage refused it',
          text: backlashSteps.refusal.value ?? 'It gave no reason.',
        }
  } catch (e) {
    appliedSaid.value = { tone: 'danger', title: 'Couldn’t apply it', text: why(messageOf(e)) }
  } finally {
    writing.value = false
  }
}
</script>

<template>
  <div v-if="served === true" class="measurements">
    <section class="calibration-part" aria-labelledby="settings-stage-range">
      <h3 id="settings-stage-range">Its range of motion</h3>
      <p>
        How far x and y move: each is driven to both ends of its travel, and the image watched to
        see where it stops following.
      </p>
      <RecordState
        v-if="record === undefined"
        :kept="kept"
        none="It isn’t measured yet."
        @again="read"
      />
      <template v-else>
        <Notice v-if="stale !== undefined" tone="warning" title="Measured on another stage">
          {{ stale }} Measure it again for this one: until then, it is taken as missing.
        </Notice>
        <p v-if="range === undefined" class="said">It isn’t measured yet.</p>
        <template v-else>
          <p>
            Measured at <time :datetime="range.made">{{ formatTime(range.made) }}</time>, its
            positions as the stage counted then: a zero set since moves them all alike.
          </p>
          <ul class="axes">
            <li v-for="axis in PLANE" :key="axis">
              {{ rangeWords(axis, range[axis]) }}
              <template v-if="focusWords(range[axis]) !== undefined">
                {{ focusWords(range[axis]) }}
              </template>
            </li>
          </ul>
          <p v-if="turned.length > 0">
            {{ turned.join(' and ') }} {{ turned.length === 1 ? 'is' : 'are' }} counted the other
            way now: {{ turned.length === 1 ? 'its' : 'their' }} ends have changed places.
          </p>
          <p v-if="range.recentred !== null">
            Recentred at
            <time :datetime="range.recentred">{{ formatTime(range.recentred) }}</time>.
          </p>
        </template>
      </template>
      <div class="runs">
        <WorkflowRun
          workflow="range_of_motion"
          label="Measure the range of motion"
          done="The range of motion is measured"
          :about="RANGE_ABOUT"
          kind="primary"
          live
          @ended="read"
        >
          <p>The sample must have plenty of detail all over, and be in focus.</p>
        </WorkflowRun>
        <WorkflowRun
          workflow="recentre"
          label="Recentre"
          done="The stage is recentred"
          :about="recentreAbout"
          live
          @ended="recentred"
        >
          <p>Then you can make the middle the stage’s zero.</p>
        </WorkflowRun>
      </div>
      <p v-if="settingZero" class="said" role="status">Setting the zero…</p>
      <Notice
        v-if="said !== undefined"
        :tone="said.tone"
        :title="said.title"
        live
        dismissible
        @dismiss="said = undefined"
      >
        <template v-if="said.text !== undefined" #default>{{ said.text }}</template>
      </Notice>
      <Dialog
        v-model:open="zeroing"
        title="Set the zero here?"
        description="The stage is at the middle of its measured range. Make where it is the zero, (0, 0, 0), for every position from now on? The zero isn’t kept: the stage’s own is the zero again when the server starts."
      >
        <template #buttons>
          <Button label="Not now" @click="zeroing = false" />
          <Button kind="primary" label="Set the zero" @click="setZero" />
        </template>
      </Dialog>
    </section>
    <section class="calibration-part" aria-labelledby="settings-stage-backlash">
      <h3 id="settings-stage-backlash">Its backlash</h3>
      <p>
        How much motion x and y lose as they turn back, measured from the image. Applied, the stage
        compensates for it: it goes that far past each target and comes back to it.
      </p>
      <RecordState
        v-if="record === undefined"
        :kept="kept"
        none="It isn’t measured yet."
        @again="read"
      />
      <template v-else>
        <p v-if="backlash === undefined" class="said">It isn’t measured yet.</p>
        <template v-else>
          <p>
            Measured at <time :datetime="backlash.made">{{ formatTime(backlash.made) }}</time>:
            turning back, x loses {{ micrometres(backlash.x.um) }}, {{ steps(backlash.x.steps) }}; y
            loses {{ micrometres(backlash.y.um) }}, {{ steps(backlash.y.steps) }}.
          </p>
        </template>
      </template>
      <p v-if="compensating !== undefined" class="now">
        The stage compensates now by {{ steps(compensating.x) }} along x,
        {{ steps(compensating.y) }} along y and {{ steps(compensating.z) }} along z{{
          backlash !== undefined && applied(backlash, compensating) ? ', as measured' : ''
        }}.
      </p>
      <div class="runs">
        <WorkflowRun
          workflow="backlash"
          label="Measure the backlash"
          done="The backlash is measured"
          :about="BACKLASH_ABOUT"
          live
          @ended="read"
        >
          <p>The sample must have plenty of detail, and be in focus.</p>
        </WorkflowRun>
        <div
          v-if="backlash !== undefined && !(compensating && applied(backlash, compensating))"
          class="apply"
        >
          <Button
            kind="primary"
            :label="writing ? 'Applying…' : 'Apply it'"
            :disabled="writing || applyBlocked !== undefined"
            @click="applying = true"
          />
          <p v-if="applyBlocked !== undefined" class="hint">{{ applyBlocked }}</p>
        </div>
      </div>
      <Notice
        v-if="appliedSaid !== undefined"
        :tone="appliedSaid.tone"
        :title="appliedSaid.title"
        live
        dismissible
        @dismiss="appliedSaid = undefined"
      >
        <template v-if="appliedSaid.text !== undefined" #default>{{ appliedSaid.text }}</template>
      </Notice>
      <Dialog
        v-model:open="applying"
        title="Compensate for the backlash?"
        :description="
          toApply === undefined
            ? 'The stage’s compensation, as measured.'
            : `The stage will go ${steps(Math.abs(toApply.x))} past each target along x, and ${steps(Math.abs(toApply.y))} along y, and come back to it; z’s is left as it is. It is kept, and put back on the stage at each start.`
        "
      >
        <template #buttons>
          <Button label="Cancel" @click="applying = false" />
          <Button kind="primary" label="Apply it" @click="apply" />
        </template>
      </Dialog>
    </section>
  </div>
</template>

<style scoped>
.measurements {
  display: flex;
  flex-direction: column;
  gap: var(--space-6);
}

.calibration-part {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
  align-items: flex-start;
}

.calibration-part > p,
.calibration-part > ul,
.calibration-part > :deep(.notice) {
  max-inline-size: 40rem;
}

.axes {
  display: grid;
  gap: var(--space-2);
  padding-inline-start: var(--space-6);
}

.runs {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
  align-items: stretch;
  inline-size: 100%;
}

.apply {
  display: grid;
  justify-items: start;
  gap: var(--space-2);
}

.said {
  color: var(--text-muted);
}

.hint {
  color: var(--text-muted);
  font-size: var(--font-size-small);
  max-inline-size: 24rem;
}
</style>
