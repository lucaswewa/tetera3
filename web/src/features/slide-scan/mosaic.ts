/**
 * A scan's live mosaic (P4.05), as the Slide Scan tab shows it growing (P4.07): the service draws
 * each frame into a JPEG as the scan takes it, and outlines where each tile went.
 *
 * - **Where:** `GET /api/v1/mosaics/{dataset}`, the latest drawing, never cached, its header
 *   `mosaic-frames` saying how many frames it has taken in; and `/tiles`, its outline, with the
 *   same header. Both are 404 until the first frame is drawn, and for a dataset that isn't a scan,
 *   such as a stack's: the tab shows the live image then.
 * - **When:** as the Gallery tells a change to the scan's dataset (P1.19), coalesced as the
 *   Gallery's own page is (`Rereader`): a scan tells one for each frame, and others as it attaches
 *   its files. Both are fetched each time; if their `mosaic-frames` differ, the older is fetched
 *   once more, so the outline drawn over the picture is the picture's.
 * - **How:** through the client (ADR-0022), with the service's token where it asks for one
 *   (ADR-0033), the picture kept as an object URL while it shows.
 */
import {
  onScopeDispose,
  ref,
  shallowRef,
  toValue,
  watch,
  type MaybeRefOrGetter,
  type Ref,
  type ShallowRef,
} from 'vue'
import { ApiError, messageOf, useClient, useThingsStore, type Client } from '../../api'
import { Rereader, type Changed } from '../gallery'
import { GALLERY, readOutline, type Outline } from './scan'

/** The header that says how many frames a drawing or an outline has taken in. */
export const MOSAIC_FRAMES = 'mosaic-frames'

/** A live mosaic's picture, as it shows. */
export interface MosaicPicture {
  /** Where it is: an object URL, revoked once another shows or it is let go. */
  readonly src: string
  /** The frames it has taken in. */
  readonly frames: number
}

/** A scan's live mosaic, while the calling scope lasts. */
export interface LiveMosaic {
  /** Its latest picture, once one is drawn. */
  readonly picture: Readonly<ShallowRef<MosaicPicture | undefined>>
  /** Its latest outline, once one is drawn. */
  readonly outline: Readonly<ShallowRef<Outline | undefined>>
  /** Whether the service says it has none: none drawn yet, or the dataset isn't a scan. */
  readonly missing: Readonly<Ref<boolean>>
  /** Why it couldn't be read, the last time it was asked, if it couldn't. */
  readonly unread: Readonly<Ref<string | undefined>>
  /** Reads it again now. */
  read(): Promise<void>
}

/** The frames `response` says it has taken in: NaN if it doesn't say. */
function framesOf(response: Response): number {
  const said = response.headers.get(MOSAIC_FRAMES)
  return said === null || said.trim() === '' ? Number.NaN : Number(said)
}

/** What the picture's fetch found. */
interface Fetched<T> {
  readonly value: T
  readonly frames: number
}

/**
 * The live mosaic of the scan `dataset` names, followed while it names one: read at once, then as
 * the Gallery tells its changes. `every` is how long a change waits for the others of its burst.
 */
export function useLiveMosaic(
  dataset: MaybeRefOrGetter<string | undefined>,
  { client = useClient(), every }: { client?: Client; every?: number } = {},
): LiveMosaic {
  const things = useThingsStore()
  const picture = shallowRef<MosaicPicture>()
  const outline = shallowRef<Outline>()
  const missing = ref(false)
  const unread = ref<string>()
  /** The dataset shown, as the last read was for it. */
  let shownFor: string | undefined
  let fetching: AbortController | undefined

  function showPicture(next: MosaicPicture | undefined): void {
    const before = picture.value
    picture.value = next
    if (before !== undefined && before.src !== next?.src) URL.revokeObjectURL(before.src)
  }

  function clear(): void {
    fetching?.abort()
    fetching = undefined
    showPicture(undefined)
    outline.value = undefined
    missing.value = false
    unread.value = undefined
  }

  async function fetchPicture(id: string, signal: AbortSignal): Promise<Fetched<Blob>> {
    const url = new URL(`mosaics/${encodeURIComponent(id)}`, client.root)
    return client.call(url, { accept: 'image/jpeg', signal }, async (response) => ({
      value: await response.blob(),
      frames: framesOf(response),
    }))
  }

  async function fetchOutline(id: string, signal: AbortSignal): Promise<Fetched<Outline>> {
    const url = new URL(`mosaics/${encodeURIComponent(id)}/tiles`, client.root)
    return client.call(url, { signal }, async (response) => {
      const read = readOutline(await response.json())
      if (read === undefined) {
        throw new ApiError('server', `the outline from ${url.pathname} isn't one`, {
          status: response.status,
        })
      }
      // Its count, as the server's header says it too.
      return { value: read, frames: read.frames }
    })
  }

  /** Reads the mosaic of the dataset named now: its picture and its outline. */
  async function read(): Promise<void> {
    const id = toValue(dataset)
    if (id === undefined) return
    fetching?.abort()
    const mine = (fetching = new AbortController())
    const { signal } = mine
    try {
      let [drawn, outlined] = await Promise.all([
        fetchPicture(id, signal),
        fetchOutline(id, signal),
      ])
      // Drawn between the two: the older is fetched again, so the outline is the picture's.
      if (drawn.frames < outlined.frames) drawn = await fetchPicture(id, signal)
      else if (outlined.frames < drawn.frames) outlined = await fetchOutline(id, signal)
      if (signal.aborted || toValue(dataset) !== id) return
      showPicture({ src: URL.createObjectURL(drawn.value), frames: drawn.frames })
      outline.value = outlined.value
      missing.value = false
      unread.value = undefined
    } catch (error) {
      if (signal.aborted || toValue(dataset) !== id) return
      if (error instanceof ApiError && error.status === 404) {
        // None drawn yet, or none to draw: the picture before, if any, was of another scan.
        missing.value = picture.value === undefined
        unread.value = undefined
        return
      }
      unread.value = messageOf(error)
    } finally {
      if (fetching === mine) fetching = undefined
    }
  }

  const rereader = new Rereader(read, every)
  watch(
    [() => things.thing(GALLERY), () => toValue(dataset)],
    ([live, id], _, onCleanup) => {
      rereader.cancel()
      if (id !== shownFor) {
        clear()
        shownFor = id
      }
      if (id === undefined) return
      void read()
      if (live === undefined) return
      onCleanup(
        live.onEvent('changed', ({ data }) => {
          if ((data as Partial<Changed> | null)?.dataset === id) rereader.changed()
        }),
      )
    },
    { immediate: true },
  )

  onScopeDispose(() => {
    rereader.dispose()
    clear()
  })

  return { picture, outline, missing, unread, read }
}
