<script setup lang="ts">
// Settings › Camera's calibration (P3.12), after microscope's `web/src/settings/CameraSettings.vue`,
// whose calibration came under its settings: the camera's calibration (P3.04), run on an empty
// view in the light, and what it found, from `calibration.camera`; the exposure and gain it
// settled on, set again with the user's word, as the camera keeps neither across a restart; then
// each part the live view corrects with, on its own (P3.06, P3.07): the darks, the flat field,
// the white balance and the colour matrix, each with its state in the current calibration set,
// run again, or taken out of the set, which turns its correction off; the background, from
// `calibration.background`; and the live view's denoising. Each run asks first, saying what must
// be under the objective, and on the simulator where to choose it; the darks switch the light off
// for their run, and on again after, saying so first. Each record is read again once a run ends.
// A record measured with another setup is stale, and said so.
import { computed, ref } from 'vue'
import { consume, messageOf, useConnectionStore, useThingsStore } from '../../api'
import Button from '../../ui/Button.vue'
import Dialog from '../../ui/Dialog.vue'
import Notice, { type Tone } from '../../ui/Notice.vue'
import {
  CAMERA,
  OBJECTIVE,
  cameraNow,
  currentSet,
  darkFor,
  exposureWords,
  framesOf,
  gainsWords,
  isMonochrome,
  modeName,
  staleWords,
} from './camera'
import CalibrationPiece from './CalibrationPiece.vue'
import LiveDenoising from './LiveDenoising.vue'
import { LIGHT, lit } from './light'
import {
  BACKGROUND_RECORD,
  CAMERA_RECORD,
  SETS_RECORD,
  isNumber,
  type DarkPart,
  type Step,
} from './records'
import RecordState from './RecordState.vue'
import { percent } from './stage'
import { useCameraConfig, useFollowed, useRecord, useServed } from './use'
import WorkflowRun from './WorkflowRun.vue'
import { formatNumber, formatTime, why } from './words'

/** The simulated instrument's Thing: where it is served, Settings › Simulation chooses its slide. */
const SIMULATION = 'simulation'

/** What each step of the camera's calibration is called. */
const STEP_NAMES: Readonly<Record<string, string>> = {
  white_balance: 'The white balance',
  flat: 'The flat field',
  background_detection: 'The background',
}

/** Why a step was skipped, as a sentence says it. */
const SKIPPED: Readonly<Record<string, string>> = {
  not_registered: 'skipped, as the microscope has none',
  monochrome: 'skipped, as the camera is monochrome',
}

const connection = useConnectionStore()
const things = useThingsStore()
const served = useServed(CAMERA)
const camera = useRecord(CAMERA_RECORD)
const background = useRecord(BACKGROUND_RECORD)
const sets = useRecord(SETS_RECORD)
const capabilities = useFollowed(CAMERA, 'capabilities', 10_000)
const mode = useFollowed(CAMERA, 'mode')
const config = useCameraConfig()
const exposure = useFollowed(CAMERA, 'exposure')
const gain = useFollowed(CAMERA, 'gain')
const objective = useServed(OBJECTIVE)
const current = useFollowed(OBJECTIVE, 'current')
const lightServed = useServed(LIGHT)
const light = useFollowed(LIGHT, 'light')
const simulated = useServed(SIMULATION)

const now = computed(() =>
  cameraNow(
    capabilities.value.value,
    mode.value.value,
    objective.value === false ? null : current.value.value,
    config.value,
  ),
)

/** Reads every record again, and the camera's settings that the runs change. */
function readAll(): void {
  void camera.read()
  void background.read()
  void sets.read()
  const thing = things.thing(CAMERA)
  for (const property of ['exposure', 'gain', 'mode']) {
    if (thing?.readable(property) === true) void thing.read(property)
  }
}

// The camera's calibration.

const calibration = computed(() =>
  camera.kept.value.state === 'kept' ? camera.kept.value.record : undefined,
)
const calibrationStale = computed(() =>
  calibration.value === undefined || now.value === undefined
    ? undefined
    : staleWords(calibration.value.setup, now.value),
)

/** A step of the camera's calibration, as a sentence says it. */
function stepWords(step: Step): string {
  const name = STEP_NAMES[step.workflow] ?? step.workflow
  return step.outcome === 'ran'
    ? `${name}: ${step.summary}`
    : `${name}: ${SKIPPED[step.reason] ?? `skipped, ${step.reason}`}.`
}

const exposureNow = computed(() =>
  isNumber(exposure.value.value) ? exposure.value.value : undefined,
)
const gainNow = computed(() => {
  const value = gain.value.value
  return isNumber(value) ? value : value === null ? null : undefined
})

/** Whether the camera is set otherwise than its calibration settled on, as after a restart. */
const unsettled = computed(() => {
  const settled = calibration.value?.exposure
  if (settled === undefined || calibrationStale.value !== undefined) return false
  if (exposureNow.value === undefined || gainNow.value === undefined) return false
  const off = Math.abs(exposureNow.value - settled.exposure) > 1e-6 * settled.exposure
  const gainOff =
    settled.gain !== null && gainNow.value !== null && Math.abs(gainNow.value - settled.gain) > 1e-9
  return off || gainOff
})

const settling = ref(false)
const setting = ref(false)
const settledSaid = ref<{ tone: Tone; title: string; text?: string }>()

async function settle(): Promise<void> {
  const settled = calibration.value?.exposure
  settling.value = false
  if (settled === undefined) return
  setting.value = true
  settledSaid.value = undefined
  try {
    const exposed = await exposure.write(settled.exposure)
    const gained =
      exposed && settled.gain !== null && gainNow.value !== null
        ? await gain.write(settled.gain)
        : exposed
    settledSaid.value =
      exposed && gained
        ? {
            tone: 'success',
            title: 'The camera is set as calibrated',
            text: `Its exposure and gain are ${exposureWords(settled.exposure, settled.gain)}.`,
          }
        : {
            tone: 'danger',
            title: 'The camera refused it',
            text: exposure.refusal.value ?? gain.refusal.value ?? 'It gave no reason.',
          }
  } catch (e) {
    settledSaid.value = {
      tone: 'danger',
      title: 'Couldn’t set the camera',
      text: why(messageOf(e)),
    }
  } finally {
    setting.value = false
  }
}

// The calibration set the live view corrects with.

const set = computed(() => {
  if (sets.kept.value.state !== 'kept' || now.value === undefined) return undefined
  return currentSet(sets.kept.value.record, now.value) ?? null
})
const version = computed(() => set.value?.version)
const monochrome = computed(() => (now.value === undefined ? false : isMonochrome(now.value)))

/** The dark the live view subtracts now, at the camera's exposure and gain. */
const darkNow = computed<DarkPart | undefined>(() => {
  const v = version.value
  if (v === undefined || exposureNow.value === undefined) return undefined
  return darkFor(v, exposureNow.value, gainNow.value ?? 1)
})

/** A master dark, as a sentence says it. */
function darkWords(dark: DarkPart): string {
  const report = dark.measured.report
  const parts = [exposureWords(dark.exposure_ms, dark.gain)]
  if (isNumber(report.frames)) parts.push(`${report.frames} frames`)
  if (isNumber(report.mean)) parts.push(`its mean ${formatNumber(report.mean)}`)
  if (isNumber(report.hot)) {
    parts.push(
      report.hot === 0 ? 'no hot pixels' : `${report.hot.toLocaleString('en-GB')} hot pixels`,
    )
  }
  return parts.join(', ')
}

const flatWords = computed(() => {
  const flat = version.value?.flat
  if (flat === undefined || flat === null) return undefined
  const at = exposureWords(flat.exposure_ms, flat.gain)
  return flat.dark === null
    ? `A master flat at ${at}, which waits for its dark: take darks at its exposure, and it applies.`
    : `A master flat at ${at}, less its dark: the live view divides each frame by it.`
})

const colourWords = computed(() => {
  const matrix = version.value?.colour_matrix
  if (matrix === undefined || matrix === null) return undefined
  const error = matrix.measured.report.matrix_error
  const patches = matrix.measured.report.patches?.length
  const fit =
    error === undefined
      ? ''
      : `: the chart’s colours within ΔE ${formatNumber(error.max, 2)} of their references, ${formatNumber(error.mean, 2)} on average`
  const over = patches === undefined ? '' : `, over ${patches} patches`
  return `Fitted after the white balance${fit}${over}.`
})

// The light, off for the darks.

/** Whether the light is on now: undefined where there is none, or it can't be read. */
const lightOn = computed(() => (lightServed.value === true ? lit(light.value.value) : undefined))
/** Whether the light was switched off for the darks' run, to be switched on again after. */
let switchedOff = false

async function setLed(on: boolean): Promise<void> {
  const td = connection.descriptions?.[LIGHT]
  if (td === undefined) return
  await consume(connection.client, LIGHT, td).run('set_led', { led_on: on })
  void things.thing(LIGHT)?.read('light')
}

async function lightOff(): Promise<void> {
  switchedOff = false
  if (lightOn.value !== true) return
  try {
    await setLed(false)
  } catch (e) {
    throw new Error(`the light couldn’t be switched off: ${messageOf(e)}`, { cause: e })
  }
  switchedOff = true
}

async function lightBack(): Promise<void> {
  if (!switchedOff) return
  switchedOff = false
  try {
    await setLed(true)
  } catch (e) {
    throw new Error(`the light couldn’t be switched on again: ${messageOf(e)}`, { cause: e })
  }
}

const backgroundRecord = computed(() =>
  background.kept.value.state === 'kept' ? background.kept.value.record : undefined,
)
const backgroundStale = computed(() =>
  backgroundRecord.value === undefined || now.value === undefined
    ? undefined
    : staleWords(backgroundRecord.value.setup, now.value),
)

const ABOUT = {
  calibration:
    'Run the camera’s calibration? On an empty view in the light, it sets the camera’s exposure and gain, then takes its white balance, its flat field and its background, each where the microscope has it: a minute or so.',
  dark: 'Take master darks? With the light off, frames are averaged at the camera’s exposure and gain, and at the flat’s where it waits for its dark, for the live view to subtract.',
  flat: 'Take a master flat? Frames of an even, lit field are averaged, for the live view to divide by: the stage moves the slide 1 mm along x and back, then along y and back, so that dust on the slide isn’t kept.',
  whiteBalance:
    'Take a white balance? On an empty, lit view, the colours’ gains are measured so that white is white in the live view.',
  colour:
    'Fit a colour matrix? Each patch of the colour chart is measured, after the white balance, and a matrix fitted that brings their colours to the chart’s: a minute or so.',
  background:
    'Measure the background? On an empty view, its colour and texture are measured, for the scans to tell a field with a sample from an empty one.',
} as const

/** What taking a part out says first. */
function takeOutAbout(part: string, correction: string): string {
  return `Take ${part} out of the current set? ${correction} until ${part === 'the darks' ? 'they are' : 'it is'} taken again. The set keeps its earlier versions.`
}
</script>

<template>
  <div v-if="served === true" class="calibrations">
    <section class="calibration-part" aria-labelledby="settings-camera-calibration">
      <h3 id="settings-camera-calibration">Its calibration</h3>
      <p>
        Run on an empty view in the light: the camera’s exposure and gain, then its white balance,
        its flat field and its background, each where the microscope has it.
      </p>
      <RecordState
        v-if="calibration === undefined"
        :kept="camera.kept.value"
        none="It isn’t calibrated yet."
        @again="camera.read"
      />
      <template v-else>
        <Notice
          v-if="calibrationStale !== undefined"
          tone="warning"
          title="Measured with another setup"
        >
          {{ calibrationStale }} Run it again for the camera as it is now: until then, it is taken
          as missing.
        </Notice>
        <p>
          Calibrated with {{ framesOf(calibration.setup)
          }}<template v-if="now !== undefined"
            >, in its mode {{ modeName(now, calibration.setup.mode) }}</template
          >, at <time :datetime="calibration.made">{{ formatTime(calibration.made) }}</time>. It
          settled on {{ exposureWords(calibration.exposure.exposure, calibration.exposure.gain) }}:
          the bright end at {{ percent(calibration.exposure.level, 0) }} of full scale.
        </p>
        <ul class="steps">
          <li v-for="step in calibration.steps" :key="step.workflow">{{ stepWords(step) }}</li>
        </ul>
        <div v-if="unsettled && exposureNow !== undefined" class="unsettled">
          <p>
            The camera is at {{ exposureWords(exposureNow, gainNow ?? null) }} now: it doesn’t keep
            its exposure and gain across a restart.
          </p>
          <Button
            :label="setting ? 'Setting them…' : 'Set them as calibrated'"
            :disabled="setting"
            @click="settling = true"
          />
        </div>
        <Notice
          v-if="settledSaid !== undefined"
          :tone="settledSaid.tone"
          :title="settledSaid.title"
          live
          dismissible
          @dismiss="settledSaid = undefined"
        >
          <template v-if="settledSaid.text !== undefined" #default>{{ settledSaid.text }}</template>
        </Notice>
        <Dialog
          v-model:open="settling"
          title="Set the camera as calibrated?"
          :description="`Set the camera’s exposure and gain to ${exposureWords(calibration.exposure.exposure, calibration.exposure.gain)}, as its calibration settled on? The live view and the captures are exposed so from then on.`"
        >
          <template #buttons>
            <Button label="Cancel" @click="settling = false" />
            <Button kind="primary" label="Set them" @click="settle" />
          </template>
        </Dialog>
      </template>
      <WorkflowRun
        workflow="camera_calibration"
        label="Run the camera’s calibration"
        done="The camera is calibrated"
        :about="ABOUT.calibration"
        kind="primary"
        live
        @ended="readAll"
      >
        <p>
          Put a clear part of the slide under the objective, or none, near focus, lit as it will be
          used, with nothing moving.
        </p>
        <p v-if="simulated === true">
          On the simulator, choose clear glass in
          <a href="#/settings/simulation">Settings › Simulation</a>.
        </p>
      </WorkflowRun>
    </section>
    <section class="calibration-part" aria-labelledby="settings-camera-parts">
      <h3 id="settings-camera-parts">Each part on its own</h3>
      <p>
        The live view corrects each frame with the parts of the camera’s current calibration set: a
        part taken out turns its correction off, and one taken again goes in.
      </p>
      <RecordState
        v-if="sets.kept.value.state !== 'kept'"
        :kept="sets.kept.value"
        none="Nothing is taken yet: the live view corrects nothing."
        @again="sets.read"
      />
      <p v-else-if="set === null" class="said">
        No set is kept for the camera as it is now: the live view corrects nothing.
      </p>
      <p v-else-if="set !== undefined">
        The current set is set {{ set.set.id }}, version {{ set.version.version }}, made at
        <time :datetime="set.version.created">{{ formatTime(set.version.created) }}</time>.
      </p>
      <div class="pieces">
        <CalibrationPiece id="settings-camera-dark" title="Darks">
          <template v-if="version !== undefined && version.darks.length > 0">
            <ul class="list">
              <li v-for="dark in version.darks" :key="`${dark.exposure_ms} ${dark.gain}`">
                {{ darkWords(dark) }}; taken at
                <time :datetime="dark.measured.at">{{ formatTime(dark.measured.at) }}</time>.
              </li>
            </ul>
            <p v-if="darkNow !== undefined">
              The live view subtracts the one at
              {{ exposureWords(darkNow.exposure_ms, darkNow.gain) }}, the camera’s exposure now.
            </p>
            <p v-else-if="exposureNow !== undefined" class="said">
              None is at the camera’s exposure now,
              {{ exposureWords(exposureNow, gainNow ?? null) }}: the live view subtracts none.
            </p>
          </template>
          <p v-else class="said">None: the live view subtracts no dark.</p>
          <template #runs>
            <WorkflowRun
              workflow="dark"
              label="Take darks"
              done="The darks are taken"
              :about="ABOUT.dark"
              :before="lightOff"
              :after="lightBack"
              @ended="readAll"
            >
              <p v-if="lightOn === true">
                The light is on: it is switched off for the darks, and on again after.
              </p>
              <p v-else-if="lightOn === false">The light is off.</p>
              <p v-else>Cover the camera, or keep any light from it, while they are taken.</p>
            </WorkflowRun>
            <WorkflowRun
              v-if="version !== undefined && version.darks.length > 0"
              workflow="dark"
              label="Take them out"
              done="The darks are taken out"
              :about="takeOutAbout('the darks', 'The live view subtracts no dark')"
              :settings="{ take_out: true }"
              @ended="readAll"
            />
          </template>
        </CalibrationPiece>
        <CalibrationPiece id="settings-camera-flat" title="The flat field">
          <template v-if="version?.flat">
            <p>
              {{ flatWords }} Taken at
              <time :datetime="version.flat.measured.at">{{
                formatTime(version.flat.measured.at)
              }}</time>.
            </p>
          </template>
          <p v-else class="said">None: the live view divides by no flat.</p>
          <template #runs>
            <WorkflowRun
              workflow="flat"
              label="Take a flat"
              done="The flat is taken"
              :about="ABOUT.flat"
              live
              @ended="readAll"
            >
              <p>
                Put a clear part of the slide under the objective, or none, lit as it will be used.
              </p>
              <p v-if="simulated === true">
                On the simulator, choose clear glass in
                <a href="#/settings/simulation">Settings › Simulation</a>.
              </p>
            </WorkflowRun>
            <WorkflowRun
              v-if="version?.flat"
              workflow="flat"
              label="Take it out"
              done="The flat is taken out"
              :about="takeOutAbout('the flat', 'The live view divides by no flat')"
              :settings="{ take_out: true }"
              @ended="readAll"
            />
          </template>
        </CalibrationPiece>
        <CalibrationPiece id="settings-camera-white-balance" title="The white balance">
          <p v-if="version?.white_balance">
            Its gains: {{ gainsWords(version.white_balance.gains) }}; measured at
            <time :datetime="version.white_balance.measured.at">{{
              formatTime(version.white_balance.measured.at)
            }}</time>.
          </p>
          <p v-else-if="monochrome" class="said">
            None: the camera is monochrome, with no colour to balance.
          </p>
          <p v-else class="said">None: the live view balances no colour.</p>
          <template #runs>
            <WorkflowRun
              workflow="white_balance"
              label="Take a white balance"
              done="The white balance is taken"
              :about="ABOUT.whiteBalance"
              :blocked="monochrome ? 'A grey camera has no colour to balance.' : undefined"
              @ended="readAll"
            >
              <p>
                Put a clear part of the slide under the objective, or none, lit as it will be used.
              </p>
            </WorkflowRun>
            <WorkflowRun
              v-if="version?.white_balance"
              workflow="white_balance"
              label="Take it out"
              done="The white balance is taken out"
              :about="takeOutAbout('the white balance', 'The live view balances no colour')"
              :settings="{ take_out: true }"
              @ended="readAll"
            />
          </template>
        </CalibrationPiece>
        <CalibrationPiece id="settings-camera-colour" title="The colour matrix">
          <p v-if="version?.colour_matrix">
            {{ colourWords }} Fitted at
            <time :datetime="version.colour_matrix.measured.at">{{
              formatTime(version.colour_matrix.measured.at)
            }}</time>.
          </p>
          <p v-else class="said">None: the live view’s colours are the camera’s.</p>
          <p v-if="!version?.white_balance && !monochrome" class="said">
            It is fitted after the white balance: take one first.
          </p>
          <template #runs>
            <WorkflowRun
              workflow="colour_matrix"
              label="Fit a colour matrix"
              done="The colour matrix is fitted"
              :about="ABOUT.colour"
              :blocked="monochrome ? 'A grey camera has no colour to correct.' : undefined"
              live
              @ended="readAll"
            >
              <p>
                Put the colour chart under the objective, its middle in the view’s middle, its first
                patch toward the stage’s least x and y, in focus.
              </p>
              <p v-if="simulated === true">
                On the simulator, choose the colour chart in
                <a href="#/settings/simulation">Settings › Simulation</a>: its middle is at the
                stage’s (0, 0).
              </p>
            </WorkflowRun>
            <WorkflowRun
              v-if="version?.colour_matrix"
              workflow="colour_matrix"
              label="Take it out"
              done="The colour matrix is taken out"
              :about="takeOutAbout('the colour matrix', 'The live view’s colours are the camera’s')"
              :settings="{ take_out: true }"
              @ended="readAll"
            />
          </template>
        </CalibrationPiece>
        <CalibrationPiece id="settings-camera-background" title="The background">
          <RecordState
            v-if="backgroundRecord === undefined"
            :kept="background.kept.value"
            none="It isn’t measured yet."
            @again="background.read"
          />
          <template v-else>
            <Notice
              v-if="backgroundStale !== undefined"
              tone="warning"
              title="Measured with another setup"
            >
              {{ backgroundStale }} Measure it again: until then, it is taken as missing.
            </Notice>
            <p>
              Measured at
              <time :datetime="backgroundRecord.made">{{ formatTime(backgroundRecord.made) }}</time>
              over {{ backgroundRecord.width.toLocaleString('en-GB') }} ×
              {{ backgroundRecord.height.toLocaleString('en-GB') }} binned pixels. A field holds a
              sample where more than {{ formatNumber(backgroundRecord.detection.coverage, 0) }} % of
              it differs from it by its {{ backgroundRecord.detection.detector }}, past a tolerance
              of {{ formatNumber(backgroundRecord.detection.tolerance, 1) }}.
            </p>
          </template>
          <template #runs>
            <WorkflowRun
              workflow="background_detection"
              label="Measure the background"
              done="The background is measured"
              :about="ABOUT.background"
              @ended="readAll"
            >
              <p>
                Put a clear part of the slide under the objective, or none, lit as it will be used.
              </p>
            </WorkflowRun>
          </template>
        </CalibrationPiece>
      </div>
    </section>
    <LiveDenoising />
  </div>
</template>

<style scoped>
.calibrations {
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

.steps,
.list {
  display: grid;
  gap: var(--space-1);
  padding-inline-start: var(--space-6);
}

.unsettled {
  display: grid;
  justify-items: start;
  gap: var(--space-2);
  max-inline-size: 40rem;
}

.pieces {
  display: grid;
  gap: var(--space-4);
  inline-size: 100%;
  max-inline-size: 48rem;
}

.said {
  color: var(--text-muted);
}
</style>
