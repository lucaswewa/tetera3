/**
 * The calibration wizard's model (P3.09): the tasks it runs, in order, and how it is asked to
 * open, from the shell, from Settings › Calibration, or from a tab that needs a calibration made,
 * as Control's double-click does without a mapping. Placed by M3's kickoff, so that the phases
 * that open it don't wait for it; P3.09 fills the dialog in. Pure, so it is tested without a page.
 */
import { readonly, ref, type DeepReadonly, type Ref } from 'vue'

/** The wizard's tasks, in the order it runs them. */
export const TASKS = ['z-direction', 'range', 'camera', 'mapping'] as const

/** One of the wizard's tasks. */
export type WizardTask = (typeof TASKS)[number]

/** What the wizard is asked to show: every task, or the ones named, in its order. */
export interface Asked {
  readonly tasks: readonly WizardTask[]
}

/**
 * The key under which this browser keeps whether the wizard may open by itself: never while it
 * is `off`. Every end-to-end test's service starts with nothing calibrated, so `e2e/api/service.ts`
 * sets it `off` for each test's pages; the wizard's own tests set it back.
 */
export const OPENS_BY_ITSELF = 'tetera.calibration-wizard'

/** What {@link OPENS_BY_ITSELF} holds while the wizard never opens by itself. */
export const OFF = 'off'

const asked = ref<Asked>()

/**
 * Opens the wizard: with `tasks` alone, in its order, or with every task. Until P3.09, the wizard
 * shows nothing.
 */
export function openWizard(tasks: readonly WizardTask[] = TASKS): void {
  asked.value = { tasks: TASKS.filter((task) => tasks.includes(task)) }
}

/** Closes the wizard. */
export function closeWizard(): void {
  asked.value = undefined
}

/** What the wizard is asked to show, while it is open; undefined while it is closed. */
export function useAsked(): DeepReadonly<Ref<Asked | undefined>> {
  return readonly(asked)
}

/** Whether `storage`, this browser's, lets the wizard open by itself. */
export function opensByItself(storage: Pick<Storage, 'getItem'>): boolean {
  return storage.getItem(OPENS_BY_ITSELF) !== OFF
}
