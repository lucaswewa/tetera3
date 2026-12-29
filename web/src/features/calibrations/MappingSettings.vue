<script setup lang="ts">
// Settings, Camera–stage mapping (P3.12), after microscope's `web/src/settings/MappingSettings.vue`:
// calibrating it, after a question and with the live image in its progress; what it found, from
// its record (ADR-0041): the matrix, the field of view, a pixel's size, when it was made and
// whether it is stale, how the image lies against the stage, and the moves the fit left out,
// each with why; what was measured, to download; and a check, a move of the stage by a quarter
// of the view each way, the live image beside it to follow. Where the record is stale or
// missing, the check is off, as its moves would be wrong.
import { computed, ref } from 'vue'
import { ApiError, consume, messageOf, useConnectionStore } from '../../api'
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import { LiveImage } from '../live-image'
import { CAMERA, OBJECTIVE, cameraNow, framesOf, staleWords } from './camera'
import { fieldOfView, leftOut, moveByShare } from './mapping'
import { MAPPING, type AxisMeasured, type CameraStageMapping } from './records'
import RecordState from './RecordState.vue'
import { STAGE, percent } from './stage'
import { useFollowed, useOptional, useRecord, useServed } from './use'
import WorkflowRun from './WorkflowRun.vue'
import { counted, formatNumber, formatTime, micrometres, steps, why } from './words'

/** The mapping's workflow (P3.02). */
const WORKFLOW = 'camera_stage_mapping'

const connection = useConnectionStore()
const { kept, read } = useRecord(MAPPING)
const camera = useServed(CAMERA)
const stage = useServed(STAGE)
const objective = useServed(OBJECTIVE)
const capabilities = useFollowed(CAMERA, 'capabilities')
const mode = useFollowed(CAMERA, 'mode')
const config = useOptional(CAMERA, 'config')
const current = useFollowed(OBJECTIVE, 'current')

const now = computed(() =>
  cameraNow(
    capabilities.value.value,
    mode.value.value,
    objective.value === false ? null : current.value.value,
    config.value,
  ),
)
const record = computed<CameraStageMapping | undefined>(() =>
  kept.value.state === 'kept' ? kept.value.record : undefined,
)
const stale = computed(() =>
  record.value === undefined || now.value === undefined
    ? undefined
    : staleWords(record.value.setup, now.value, 'binning and region'),
)
const field = computed(() => (record.value === undefined ? undefined : fieldOfView(record.value)))

/** The matrix's value as the table shows it: µm, to four decimals, a near nothing as 0. */
function cell(value: number): string {
  return formatNumber(value, 4)
}

const fieldWords = computed(() => {
  const f = field.value
  if (f === undefined) return ''
  const size = `${formatNumber(f.widthUm)} × ${micrometres(f.heightUm)}`
  if (f.widthSteps === undefined || f.heightSteps === undefined) return size
  const n = (v: number) => v.toLocaleString('en-GB')
  return `${size}, ${n(f.widthSteps)} × ${steps(f.heightSteps)}`
})

const pixelWords = computed(() => {
  const r = record.value
  if (r === undefined) return ''
  const um = micrometres(r.geometry.pixel_um, 4)
  return r.step_um > 0
    ? `${um} on the stage, ${formatNumber(r.geometry.pixel_um / r.step_um, 2)} steps`
    : `${um} on the stage`
})

const lieWords = computed(() => {
  const g = record.value?.geometry
  if (g === undefined) return ''
  const turned = `Turned ${formatNumber(g.rotation_deg)}°`
  const mirrored = g.mirrored ? 'mirrored' : 'not mirrored'
  const longer =
    Math.abs(g.anisotropy) < 0.0005
      ? 'its pixels square'
      : `its pixels ${percent(Math.abs(g.anisotropy))} longer ${g.anisotropy > 0 ? 'across than down' : 'down than across'}`
  return `${turned}, ${mirrored}; ${longer}, its axes ${formatNumber(Math.abs(g.skew_deg))}° from square.`
})

const fitWords = computed(() => {
  const r = record.value
  if (r === undefined) return ''
  const keptMoves = r.axes.reduce((sum, axis) => sum + axis.kept, 0)
  return `${keptMoves} of ${counted(r.moves.length, 'move')} kept, which stray from it by ${percent(r.residual)}.`
})

/** What was measured on `axis`, as a sentence says it. */
function axisWords(axis: AxisMeasured): string {
  const parts = [`Moves of ${micrometres(axis.move_um)}: ${axis.kept} kept`]
  if (axis.play > 0) parts.push(`${axis.play} left out, taking up the stage’s play`)
  if (axis.unsure > 0) parts.push(`${axis.unsure} left out, their registration unsure`)
  const backlash =
    axis.backlash_um === null ? '' : `; the stage’s backlash ${micrometres(axis.backlash_um)}`
  return `${parts.join(', ')}${backlash}.`
}

const left = computed(() => (record.value === undefined ? [] : leftOut(record.value)))

/** Saves the record, as microscope's `Download the calibration data` did. */
function download(): void {
  const r = record.value
  if (r === undefined) return
  const file = new Blob([JSON.stringify(r, null, 2)], { type: 'application/json' })
  const link = document.createElement('a')
  link.href = URL.createObjectURL(file)
  link.download = `camera_stage_mapping_${r.made.replace(/[:.]/g, '-')}.json`
  link.hidden = true
  document.body.append(link)
  link.click()
  link.remove()
  setTimeout(() => URL.revokeObjectURL(link.href), 60_000)
}

const ABOUT =
  'Calibrate how the stage moves the image? It moves the stage along x and along y for a minute or so, and follows the image: the moves by a click, the scans’ steps and the stitching use what it finds.'

/** The check's moves: the image's content, a quarter of the view each way. */
const CHECKS = [
  { label: 'Left', share: { x: -0.25, y: 0 }, way: 'left' },
  { label: 'Right', share: { x: 0.25, y: 0 }, way: 'right' },
  { label: 'Up', share: { x: 0, y: -0.25 }, way: 'up' },
  { label: 'Down', share: { x: 0, y: 0.25 }, way: 'down' },
] as const

type Check = (typeof CHECKS)[number]

const moving = ref(false)
const moved = ref<string>()
const failure = ref<{ title: string; text: string }>()

const checkBlocked = computed(() => {
  if (record.value === undefined) return 'Calibrate first: the check moves as the mapping says.'
  if (stale.value !== undefined) return 'Calibrate again first: the mapping is of another setup.'
  return undefined
})

async function check(which: Check): Promise<void> {
  const r = record.value
  const td = connection.descriptions?.[STAGE]
  if (r === undefined || td === undefined || moving.value) return
  const by = moveByShare(r, which.share)
  moving.value = true
  moved.value = undefined
  failure.value = undefined
  try {
    await consume(connection.client, STAGE, td).run('move_relative', { x: by.x, y: by.y })
    moved.value = `Moved the stage ${micrometres(by.x)} along x and ${micrometres(by.y)} along y: the image should have moved a quarter of the view ${which.way}.`
  } catch (e) {
    const locked = e instanceof ApiError && e.kind === 'busy'
    failure.value = {
      title: locked ? 'The microscope is busy' : 'Couldn’t move the stage',
      text: why(messageOf(e)),
    }
  } finally {
    moving.value = false
  }
}
</script>

<template>
  <div class="mapping">
    <p v-if="connection.descriptions === undefined" class="said" role="status">
      Reading what the microscope has…
    </p>
    <p v-else-if="camera === false || stage === false" class="said">
      This microscope has no {{ camera === false ? 'camera' : 'stage' }}: there is no mapping to
      calibrate.
    </p>
    <template v-else>
      <section class="calibration-part" aria-labelledby="mapping-measured">
        <h3 id="mapping-measured">How the stage moves the image</h3>
        <p>
          The stage moves along x and along y, and the image is followed. What is found turns a move
          in the image into one of the stage: Control’s moves by a click, the scans’ steps and the
          stitching use it.
        </p>
        <RecordState
          v-if="record === undefined"
          :kept="kept"
          none="It isn’t calibrated yet."
          @again="read"
        />
        <template v-else>
          <Notice v-if="stale !== undefined" tone="warning" title="Measured with another setup">
            {{ stale }} Calibrate again for the camera as it is now: until then, it is taken as
            missing.
          </Notice>
          <p>
            Calibrated with {{ framesOf(record.setup) }}, at
            <time :datetime="record.made">{{ formatTime(record.made) }}</time>.
          </p>
          <dl class="facts">
            <dt>The stage’s move for a pixel</dt>
            <dd>
              <table class="matrix">
                <caption class="visually-hidden">
                  The image-to-stage matrix, µm of the stage for a pixel of the image
                </caption>
                <thead>
                  <tr>
                    <td />
                    <th scope="col">A pixel right</th>
                    <th scope="col">A pixel down</th>
                  </tr>
                </thead>
                <tbody>
                  <tr v-for="(row, i) in record.image_to_stage" :key="i">
                    <th scope="row">{{ i === 0 ? 'x, µm' : 'y, µm' }}</th>
                    <td v-for="(value, j) in row" :key="j" class="number">{{ cell(value) }}</td>
                  </tr>
                </tbody>
              </table>
            </dd>
            <dt>The field of view</dt>
            <dd>{{ fieldWords }}</dd>
            <dt>A pixel</dt>
            <dd>{{ pixelWords }}</dd>
            <dt>The image against the stage</dt>
            <dd>{{ lieWords }}</dd>
            <dt>The fit</dt>
            <dd>{{ fitWords }}</dd>
            <template v-for="axis in record.axes" :key="axis.axis">
              <dt>Along {{ axis.axis }}</dt>
              <dd>{{ axisWords(axis) }}</dd>
            </template>
          </dl>
          <div v-if="left.length > 0" class="left-out">
            <p>The moves the fit left out:</p>
            <ul>
              <li v-for="line in left" :key="line">{{ line }}</li>
            </ul>
          </div>
          <Button label="Download what was measured" @click="download" />
        </template>
        <WorkflowRun
          :workflow="WORKFLOW"
          label="Calibrate"
          done="The camera–stage mapping is calibrated"
          :about="ABOUT"
          kind="primary"
          live
          @ended="read"
        >
          <p>
            Put a sample with plenty of detail under the objective, in focus. The microscope is busy
            while it runs.
          </p>
        </WorkflowRun>
      </section>
      <section class="calibration-part" aria-labelledby="mapping-check">
        <h3 id="mapping-check">Check it</h3>
        <p>
          Each button moves the stage so that the image moves a quarter of the view that way, as the
          mapping says: the image should follow.
        </p>
        <div class="check">
          <div class="image">
            <LiveImage label="The live image, small" :show-rate="false" />
          </div>
          <div class="moves">
            <div class="buttons" role="group" aria-label="Move the image">
              <Button
                v-for="one in CHECKS"
                :key="one.way"
                :label="one.label"
                :icon="one.way"
                :disabled="moving || checkBlocked !== undefined"
                @click="check(one)"
              />
            </div>
            <p v-if="checkBlocked !== undefined" class="hint">{{ checkBlocked }}</p>
            <p v-else-if="moving" class="hint" role="status">Moving the stage…</p>
            <p v-else-if="moved !== undefined" class="hint" role="status">{{ moved }}</p>
            <Notice
              v-if="failure !== undefined"
              tone="danger"
              :title="failure.title"
              live
              dismissible
              @dismiss="failure = undefined"
            >
              {{ failure.text }}
            </Notice>
          </div>
        </div>
      </section>
    </template>
  </div>
</template>

<style scoped>
.mapping {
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
.calibration-part > :deep(.notice) {
  max-inline-size: 40rem;
}

.said {
  color: var(--text-muted);
}

.facts {
  display: grid;
  grid-template-columns: auto 1fr;
  gap: var(--space-2) var(--space-4);
  align-items: baseline;
  margin: 0;
  max-inline-size: 48rem;
}

.facts dt {
  color: var(--text-muted);
}

.facts dd {
  margin: 0;
}

.matrix {
  border-collapse: collapse;
  font-variant-numeric: tabular-nums;
}

.matrix th,
.matrix td {
  padding: 0 var(--space-2);
  font-weight: var(--weight-regular);
}

.matrix thead th {
  color: var(--text-muted);
  font-size: var(--font-size-small);
}

.matrix tbody th {
  color: var(--text-muted);
  text-align: start;
}

.matrix .number {
  text-align: end;
  border-inline: var(--hairline) solid var(--line-field);
}

.left-out ul {
  padding-inline-start: var(--space-6);
}

.check {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-4);
  align-items: flex-start;
}

.image {
  inline-size: 20rem;
  max-inline-size: 100%;
  aspect-ratio: 4 / 3;
  overflow: hidden;
  border: var(--hairline) solid var(--line-hairline);
  border-radius: var(--radius-control);
}

.moves {
  display: grid;
  gap: var(--space-2);
  min-inline-size: 0;
  max-inline-size: 28rem;
}

.buttons {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
}

.hint {
  color: var(--text-muted);
  font-size: var(--font-size-small);
}
</style>
