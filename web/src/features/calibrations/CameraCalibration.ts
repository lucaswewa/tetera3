import { defineComponent } from 'vue'

/**
 * Settings › Camera's calibration (P3.12), mounted where P1.28's section ends by M3's kickoff: the
 * camera's calibration run, and each of its parts, darks, flat, white balance, colour matrix and
 * background, with its state. It renders nothing until P3.12 writes it in this folder, where a
 * component of its own takes this one's place.
 */
export default defineComponent({ name: 'CameraCalibration', render: () => null })
