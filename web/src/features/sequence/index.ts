/**
 * The Sequence tab (P4.08): OpenFlexure's timelapse over P4.06's `sequence` workflow, set up, run,
 * watched and found in the Gallery. The tab's view, `src/views/Sequence.vue`, shows
 * `SequencePage`.
 */
export { default as SequencePage } from './SequencePage.vue'
export { TICK, toneOf, useSequenceRun, type Said, type SequenceRun, type Shown } from './run'
export {
  GALLERY,
  LOG_SHOWN,
  SEQUENCE,
  clock,
  counted,
  endOf,
  holderOf,
  keptOf,
  linesOf,
  outputOf,
  planOf,
  pointsOf,
  progressOf,
  readLog,
  readMetadata,
  sentence,
  spoken,
  standingOf,
  type EndFacts,
  type EndSaid,
  type Ending,
  type LogLine,
  type Phase,
  type Progress,
  type SequenceJob,
  type SequenceMetadata,
  type SequenceOutput,
  type Standing,
  type Told,
} from './sequence'
