/**
 * The live image (P1.20), for every tab that shows what the camera sees: View shows it over the
 * whole window, Control beside its controls, Settings small. A tab puts `LiveImage` in a box of
 * its own size; the image fits or fills it.
 */
export { default as LiveImage } from './LiveImage.vue'
export { default as ImageButton } from './ImageButton.vue'
export { FITS, pointOn, type Fit, type Point, type Size } from './fit'
export { CAPTURE_EVENT, FLASH_MS, flashLiveImages, useFlashes, type ThingEventName } from './flash'
export { LIVE_ICONS } from './icons'
export {
  DEFAULT_PREFERENCES,
  PREFERENCES_KEY,
  readPreferences,
  useLiveImagePreferences,
  type LiveImagePreferences,
} from './preferences'
export { RATE_WINDOW, formatRate } from './rate'
export { MJPEG_STREAM, PREVIEW, type LiveSource } from './source'
