/**
 * The calibrations in Settings (P3.12): each of M3's calibrations on its own, shown, run again,
 * and its result applied with the user's word. Settings › Camera ends with `CameraCalibration`,
 * Settings › Stage with `StageMeasurements`, and Settings › Camera–stage mapping is
 * `MappingSettings` (P3.00's places, P1.28's sections).
 */
export { default as CameraCalibration } from './CameraCalibration.vue'
export { default as MappingSettings } from './MappingSettings.vue'
export { default as StageMeasurements } from './StageMeasurements.vue'
export {
  BACKGROUND_RECORD,
  CAMERA_RECORD,
  MAPPING,
  SETS_RECORD,
  STAGE_RECORD,
  interpret,
  type Kept,
  type RecordKind,
} from './records'
