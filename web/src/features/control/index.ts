/**
 * The Control tab (P1.26): the stage's, the camera's and the light's controls beside the live
 * image, and a capture button. Its preferences, how far and which way a press moves the stage,
 * are kept in this browser; Settings (P1.28) changes them through `useControlPreferences`.
 */
export { default as ControlPage } from './ControlPage.vue'
export {
  AXES,
  CONTROL_PREFERENCES_KEY,
  DEFAULT_CONTROL_PREFERENCES,
  STEP_LIMITS,
  isStep,
  readControlPreferences,
  useControlPreferences,
  type Axis,
  type ControlPreferences,
  type Inversion,
  type Steps,
} from './preferences'
