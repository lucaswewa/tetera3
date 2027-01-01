/**
 * The Slide Scan tab (P4.07): OpenFlexure's slide scan over the service's scan workflows, P4.02's
 * among them, chosen and set up, run, watched as its live mosaic grows (P4.05), and found in the
 * Gallery, stitched. The tab's view, `src/views/SlideScan.vue`, shows `SlideScanPage`.
 */
export { default as SlideScanPage } from './SlideScanPage.vue'
export { MOSAIC_FRAMES, useLiveMosaic, type LiveMosaic, type MosaicPicture } from './mosaic'
export {
  DEFAULT_PREFERENCES,
  PREFERENCES_KEY,
  readPreferences,
  useSlideScanPreferences,
  type SlideScanPreferences,
} from './preferences'
export { TICK, failureOf, toneOf, useScanRun, type Said, type ScanRun, type Shown } from './run'
export {
  EXTENSIONS,
  GALLERY,
  HISTO,
  LOG_SHOWN,
  SCAN,
  chosenOf,
  clock,
  counted,
  endOf,
  holderOf,
  imagesOf,
  lineOf,
  linesOf,
  madeOf,
  outputOf,
  readLog,
  readOutline,
  saidOf,
  scansOf,
  sentence,
  siteProgressOf,
  stitchedOf,
  stitchingSaid,
  takenOf,
  type EndFacts,
  type EndPhase,
  type EndSaid,
  type Ending,
  type Failure,
  type Images,
  type LogLine,
  type Outline,
  type Said as ProgressSaid,
  type ScanJob,
  type ScanOutput,
  type ScanWorkflow,
  type SiteProgress,
  type SitePhase,
  type Stitching,
  type Taken,
  type Tile,
  type Told,
} from './scan'
