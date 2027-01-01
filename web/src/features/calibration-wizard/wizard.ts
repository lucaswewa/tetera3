/**
 * The calibration wizard's model (P3.09): the tasks it runs, in order, and how it is asked to
 * open, from the shell, from Settings › Calibration, or from a tab that needs a calibration made,
 * as Control's double-click does without a mapping. Placed by M3's kickoff, so that the phases
 * that open it don't wait for it. And what the wizard was told to put off: the tasks it was
 * closed on, or skipped, while it opened by itself, which it doesn't open for again until the
 * service's next start, kept as the app's preference in this browser. And what a step says it
 * did, its workflows' summaries and its own words each a sentence (P4.12). Pure, so it is tested
 * without a page.
 */
import { readonly, ref, type DeepReadonly, type Ref } from 'vue'

/** The wizard's tasks, in the order it runs them. */
export const TASKS = ['z-direction', 'range', 'camera', 'mapping'] as const

/** One of the wizard's tasks. */
export type WizardTask = (typeof TASKS)[number]

/** Who asked the wizard to open. */
export type Opener =
  /** It opened by itself, on connecting, with the tasks that need it. */
  | 'itself'
  /** Settings › Calibration, with every task. */
  | 'settings'
  /** Another tab, with the tasks it needs, as Control's double-click without a mapping. */
  | 'tab'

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

/**
 * The key under which this browser keeps the tasks put off, and the service's start they were
 * put off in, its `system.started`: `{"started": "…", "tasks": ["camera"]}`.
 */
export const PUT_OFF = 'tetera.calibration-wizard.put-off'

const asked = ref<Asked>()

/**
 * Who asked the wizard to open, the last time it opened. It is kept apart from what the wizard
 * was asked to show, so that {@link Asked} keeps the shape M3's kickoff gave it: P3.10's tests
 * read it whole.
 */
const opener = ref<Opener>('tab')

/**
 * Opens the wizard: with `tasks` alone, in its order, or with every task; asked by `by`, another
 * tab unless told.
 */
export function openWizard(tasks: readonly WizardTask[] = TASKS, by: Opener = 'tab'): void {
  // Told first, so that who asked is right as soon as it opens.
  opener.value = by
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

/** Who asked the wizard to open, the last time it opened: another tab, unless told. */
export function useOpener(): DeepReadonly<Ref<Opener>> {
  return readonly(opener)
}

/** Whether `storage`, this browser's, lets the wizard open by itself. */
export function opensByItself(storage: Pick<Storage, 'getItem'>): boolean {
  return storage.getItem(OPENS_BY_ITSELF) !== OFF
}

/** What was put off, as {@link PUT_OFF} keeps it. */
export interface PutOff {
  /** The service's start it was put off in: its `system.started`. */
  readonly started: string
  readonly tasks: readonly WizardTask[]
}

function isTask(value: unknown): value is WizardTask {
  return (TASKS as readonly unknown[]).includes(value)
}

/** What `storage` says was put off; none if it says nothing that reads as it. */
export function readPutOff(storage: Pick<Storage, 'getItem'>): PutOff | undefined {
  let kept: unknown
  try {
    kept = JSON.parse(storage.getItem(PUT_OFF) ?? 'null')
  } catch {
    return undefined
  }
  if (typeof kept !== 'object' || kept === null) return undefined
  const { started, tasks } = kept as { started?: unknown; tasks?: unknown }
  if (typeof started !== 'string' || !Array.isArray(tasks)) return undefined
  return { started, tasks: TASKS.filter((task) => tasks.filter(isTask).includes(task)) }
}

/**
 * The tasks put off in the service's start `started`: none once it has started again. A service
 * that doesn't say when it started keeps none past the page.
 */
export function putOffNow(storage: Pick<Storage, 'getItem'>, started: string): WizardTask[] {
  const kept = readPutOff(storage)
  return kept === undefined || kept.started !== started ? [] : [...kept.tasks]
}

/** Puts `tasks` off until the service starts again, with those put off already in this start. */
export function putOff(
  storage: Pick<Storage, 'getItem' | 'setItem'>,
  started: string,
  tasks: readonly WizardTask[],
): void {
  const all = [...putOffNow(storage, started), ...tasks]
  const kept: PutOff = { started, tasks: TASKS.filter((task) => all.includes(task)) }
  storage.setItem(PUT_OFF, JSON.stringify(kept))
}

/**
 * `texts` as sentences, one after another: each that is given, trimmed, ended with a full stop
 * unless it ends as a sentence already, as workflows' summaries end without one. Its first letter
 * is kept as it is, as a summary may begin with an axis's name, `x`. Undefined if none is given.
 */
export function sentences(texts: readonly (string | undefined)[]): string | undefined {
  const said = texts
    .map((text) => text?.trim())
    .filter((text): text is string => text !== undefined && text !== '')
    .map((text) => (/[.!?…]$/.test(text) ? text : `${text}.`))
  return said.length === 0 ? undefined : said.join(' ')
}
