import { defineComponent } from 'vue'

/**
 * The calibration wizard (P3.09), mounted once in the shell by M3's kickoff: the dialog that runs
 * the calibrations in order, opened by itself on connecting when one is missing or stale, and by
 * `openWizard`. It renders nothing until P3.09 writes it in this folder, where a component of its
 * own takes this one's place.
 */
export default defineComponent({ name: 'CalibrationWizard', render: () => null })
