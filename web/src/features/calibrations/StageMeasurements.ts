import { defineComponent } from 'vue'

/**
 * Settings › Stage's measurements (P3.12), mounted where P1.28's section ends by M3's kickoff: the
 * range of motion test, recentring and the backlash, each with what it found. It renders nothing
 * until P3.12 writes it in this folder, where a component of its own takes this one's place.
 */
export default defineComponent({ name: 'StageMeasurements', render: () => null })
