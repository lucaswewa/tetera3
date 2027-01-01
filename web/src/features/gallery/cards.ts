/**
 * What the Gallery shows of a dataset (P1.27), as the `gallery` Thing gives it (P1.19): its
 * entry, its card as its card type fills it in (ADR-0010), and where its files are. Each link is
 * a path under the API, so the app builds none: it only resolves them against the client's root.
 */
import type { DataOf, DataSchema, OutputOf, ValueOf } from '../../api'

/** A card type, as `card_types` lists it. */
export type CardType = ValueOf<'gallery', 'card_types'>[number]

/** What can be done with the datasets selected, as `bulk_actions` lists it. */
export type BulkAction = ValueOf<'gallery', 'bulk_actions'>[number]

/** A page of the datasets, as `list_data` gives it. */
export type Listed = OutputOf<'gallery', 'list_data'>

/** A dataset as the Gallery lists it: its card, its frames, and where its files are. */
export type Entry = Listed['entries'][number]

/** A dataset's card. */
export type Card = Entry['card']

/** A dataset's kind. */
export type Kind = Card['kind']

/** One of a card's fields. */
export type CardField = Card['fields'][number]

/** One of a card's actions. */
export type CardAction = Card['actions'][number]

/** One of a card's downloads. */
export type CardDownload = Card['downloads'][number]

/** A dataset, all of it but its frames, as `details` gives it. */
export type Details = OutputOf<'gallery', 'details'>

/** A frame, as `frames` gives it: its record, and where its pixels and preview are. */
export type FrameItem = OutputOf<'gallery', 'frames'>[number]

/** What deleting did, as `delete_data` and `delete_all_data` say. */
export type Deleted = OutputOf<'gallery', 'delete_data'>

/** A change to what the store holds, as `changed` tells it. */
export type Changed = DataOf<'gallery', 'changed'>

/** How a time is written: the browser's own locale and zone, unless a test fixes them. */
export interface TimeFormat {
  readonly locale?: string | undefined
  readonly timeZone?: string | undefined
}

/** A moment in RFC 3339, as the reader's clock shows it, or as given if it isn't one. */
export function formatTime(moment: string, { locale, timeZone }: TimeFormat = {}): string {
  const date = new Date(moment)
  if (Number.isNaN(date.getTime())) return moment
  return new Intl.DateTimeFormat(locale, {
    dateStyle: 'medium',
    timeStyle: 'medium',
    timeZone,
  }).format(date)
}

/** What a field shows: its text, or its time as the reader's clock shows it. */
export function fieldText(field: CardField, format: TimeFormat = {}): string {
  return field.value.type === 'time' ? formatTime(field.value.value, format) : field.value.value
}

/** `link`, a path under the API, as a URL against `root`, the client's. */
export function resolve(link: string, root: URL): string {
  return new URL(link, root).href
}

/** A frames viewer's link for frame `index`: its template with the frame's number put in. */
export function frameLink(template: string, index: number): string {
  return template.replaceAll('{index}', String(index))
}

/** When a sequence's frame was taken, as its record says: ms since the sequence began. */
export function elapsedOf(item: FrameItem): number | undefined {
  const elapsed = item.frame.record.place?.point?.elapsed
  return typeof elapsed === 'number' && Number.isFinite(elapsed) ? elapsed : undefined
}

/**
 * `ms` since a sequence began, as the viewer says a frame's time: `h:mm:ss.s`, to the tenth of a
 * second, as a sequence's frames may be half a second apart (ADR-0050); never below 0.
 */
export function sinceStart(ms: number): string {
  const tenths = Number.isFinite(ms) ? Math.max(0, Math.round(ms / 100)) : 0
  const h = Math.floor(tenths / 36_000)
  const m = Math.floor(tenths / 600) % 60
  const s = Math.floor(tenths / 10) % 60
  return `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}.${tenths % 10}`
}

/**
 * What one of a card's actions is given for `dataset`, by its input's schema in its Thing's
 * description: a workflow's `run`, whose input has settings and no dataset of its own, takes the
 * dataset in its settings, `{"settings": {"dataset": …}}` (P4.04's Stitch again); any other,
 * `{ dataset }`, as P1.27 gave it.
 */
export function actionInput(
  input: DataSchema | undefined,
  dataset: string,
): Record<string, unknown> {
  const properties = input?.properties
  if (properties?.dataset === undefined && properties?.settings !== undefined) {
    return { settings: { dataset } }
  }
  return { dataset }
}

/** What an action's output says it did, in a sentence of its own: a workflow's job's summary. */
export function summaryOf(output: unknown): string | undefined {
  if (typeof output !== 'object' || output === null) return undefined
  const { result } = output as { result?: unknown }
  if (typeof result !== 'object' || result === null) return undefined
  const { summary } = result as { summary?: unknown }
  if (typeof summary !== 'string' || summary.trim() === '') return undefined
  const said = summary.trim()
  const capital = said.charAt(0).toUpperCase() + said.slice(1)
  return /[.!?]$/.test(capital) ? capital : `${capital}.`
}

/**
 * Whether the viewer opens the dataset: its type has a viewer, and, if the viewer shows its
 * frames, it has one to show.
 */
export function viewable(entry: Entry): boolean {
  const { type } = entry.card.viewer
  return type !== 'none' && (type !== 'frames' || entry.frames > 0)
}

/** A download as the card offers it: its label, where it is, and whether it is secondary. */
export interface Offered {
  readonly label: string
  readonly href: string
  readonly secondary: boolean
}

/** The card's downloads, each with its link: they come in the card's order. */
export function downloadsOf(entry: Entry, root: URL): Offered[] {
  return entry.card.downloads.flatMap((download, i) => {
    const link = entry.links.downloads[i]
    return link === undefined
      ? []
      : [{ label: download.label, href: resolve(link, root), secondary: download.secondary }]
  })
}

/** The kinds the card types `types` show between them. */
export function kindsOf(types: readonly CardType[]): ReadonlySet<Kind> {
  return new Set(types.flatMap((type) => type.kinds))
}

/** Why a dataset was kept, as a sentence's end: `is being written`, or what the store said. */
export function keptBecause(reason: string): string {
  if (/^busy\b/i.test(reason)) return 'is being written'
  const said = reason.replace(/^[a-z_]+:\s*/i, '').trim()
  return said === '' ? 'was kept' : `was kept: ${said}`
}

/** What a page of the Gallery says of the datasets a deletion kept, by name where it shows them. */
export function keptLines(deleted: Deleted, shown: readonly Entry[]): string[] {
  return deleted.kept.map(({ dataset, reason }) => {
    const name = shown.find((entry) => entry.card.dataset === dataset)?.card.name
    return `${name ?? 'A dataset'} ${keptBecause(reason)}.`
  })
}
