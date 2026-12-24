/**
 * A capture from the Control tab (P1.26): a run of P1.24's `capture` workflow with nothing set
 * for the run alone, so as it is set. Its job names the dataset it made, which the store keeps
 * (ADR-0010), and the `gallery` Thing (P1.19) says what it is called and where its files are:
 * each a path under the API, which the app resolves and never builds.
 */
import type { OutputOf } from '../../api'

/** The capture workflow's Thing. */
export const CAPTURE = 'capture'

/** The Gallery's Thing. */
export const GALLERY = 'gallery'

/** A capture's job, as `run` ends with it. */
export type CaptureJob = OutputOf<'capture', 'run'>

/** A dataset, as the Gallery's `details` gives it. */
export type Details = OutputOf<'gallery', 'details'>

/** The dataset a capture's job made: its output's, else the first the job recorded. */
export function datasetOf(job: CaptureJob): string | undefined {
  const output: unknown = job.result?.output
  if (typeof output === 'object' && output !== null) {
    const dataset: unknown = (output as { dataset?: unknown }).dataset
    if (typeof dataset === 'string') return dataset
  }
  return job.result?.datasets[0]
}

/** A download offered: its label, and where it is. */
export interface Offered {
  readonly label: string
  readonly href: string
}

/** What the tab says of a capture taken: its name, and its first download, the primary. */
export interface Captured {
  readonly name: string | undefined
  readonly download: Offered | undefined
}

/** A capture of which nothing more is known. */
export const UNNAMED: Captured = { name: undefined, download: undefined }

/** What the tab says of the dataset that `details` describes: its links resolved against `root`. */
export function capturedOf(details: Details, root: URL): Captured {
  const { card, links } = details.entry
  const first = card.downloads[0]
  const link = links.downloads[0]
  return {
    name: card.name,
    download:
      first === undefined || link === undefined
        ? undefined
        : { label: first.label, href: new URL(link, root).href },
  }
}
