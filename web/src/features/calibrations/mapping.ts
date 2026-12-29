/**
 * The camera–stage mapping's arithmetic, as Settings shows it (P3.02, ADR-0041): the matrix
 * moves the image's content by a pixel of the frames measured, its first column a pixel right,
 * its second a pixel down. So the field of view is the matrix times the frames' width and their
 * height, in µm, and in the stage's steps where the record keeps the step; and the stage's move
 * that moves the content by a share of the view is the matrix times that share of the frames.
 * A share of the view is the same whatever the binning, so a check made that way needs neither.
 */
import type { CameraStageMapping, MappingMove, Vector } from './records'

/** The field of view on the stage. */
export interface FieldOfView {
  /** The stage's move that moves the content right by the frames' width, µm. */
  readonly across: Vector
  /** The stage's move that moves the content down by the frames' height, µm. */
  readonly down: Vector
  /** Its width on the stage, µm. */
  readonly widthUm: number
  /** Its height on the stage, µm. */
  readonly heightUm: number
  /** Its width in the stage's steps: none where the record keeps no step. */
  readonly widthSteps: number | undefined
  /** Its height in steps. */
  readonly heightSteps: number | undefined
}

/** The stage's move, µm, that moves the content by `d`, pixels of the frames measured. */
export function stageMove(mapping: CameraStageMapping, d: Vector): Vector {
  const [[a, b], [c, e]] = mapping.image_to_stage
  return { x: a * d.x + b * d.y, y: c * d.x + e * d.y }
}

/** The field of view of the frames measured. */
export function fieldOfView(mapping: CameraStageMapping): FieldOfView {
  const { width, height } = mapping.setup
  const across = stageMove(mapping, { x: width, y: 0 })
  const down = stageMove(mapping, { x: 0, y: height })
  const widthUm = Math.hypot(across.x, across.y)
  const heightUm = Math.hypot(down.x, down.y)
  const step = mapping.step_um > 0 && Number.isFinite(mapping.step_um) ? mapping.step_um : undefined
  return {
    across,
    down,
    widthUm,
    heightUm,
    widthSteps: step === undefined ? undefined : Math.round(widthUm / step),
    heightSteps: step === undefined ? undefined : Math.round(heightUm / step),
  }
}

/** The stage's move that moves the image's content by `share` of the view, across and down. */
export function moveByShare(mapping: CameraStageMapping, share: Vector): Vector {
  const { width, height } = mapping.setup
  return stageMove(mapping, { x: share.x * width, y: share.y * height })
}

/**
 * A run's moves the fit left out, `count` of them, all for the same reason, as a sentence says
 * it. A run is numbered from 1, as the workflow's progress numbers it: the record counts from 0.
 */
export function leftOutWords(move: MappingMove, count = 1): string {
  const which = `Run ${move.run + 1} along ${move.axis}`
  return move.left_out === 'play'
    ? `${which}: its ${count === 1 ? 'first move' : `first ${count} moves`}, as ${count === 1 ? 'it' : 'they'} took up the stage’s play`
    : `${which}: ${count === 1 ? 'a move' : `${count} moves`}, as ${count === 1 ? 'its registration wasn’t' : 'their registrations weren’t'} sure`
}

/** The moves left out, grouped by axis, run and why: a line for each group. */
export function leftOut(mapping: CameraStageMapping): string[] {
  const groups = new Map<string, { move: MappingMove; count: number }>()
  for (const move of mapping.moves) {
    if (move.left_out === null) continue
    const key = `${move.axis} ${move.run} ${move.left_out}`
    const found = groups.get(key)
    if (found === undefined) groups.set(key, { move, count: 1 })
    else found.count += 1
  }
  return [...groups.values()].map(({ move, count }) => leftOutWords(move, count))
}
