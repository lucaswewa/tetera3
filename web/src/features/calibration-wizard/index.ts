/**
 * The calibration wizard (P3.09): a dialog of tasks that calibrates a new instrument in order, the
 * stage's z direction and range, the camera, then the camera–stage mapping, mounted in the shell;
 * and Settings › Calibration, each calibration's state and the wizard started again. M3's kickoff
 * placed them, and `openWizard`, which other tabs call; P3.09 fills them in.
 */
export { default as CalibrationSettings } from './CalibrationSettings.vue'
export { default as CalibrationWizard } from './CalibrationWizard'
export {
  OFF,
  OPENS_BY_ITSELF,
  TASKS,
  closeWizard,
  openWizard,
  opensByItself,
  useAsked,
  type Asked,
  type WizardTask,
} from './wizard'
