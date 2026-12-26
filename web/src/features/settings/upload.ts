/**
 * A picture laid on the simulated slide (P1.28): its file's bytes, as they are, PUT to the link
 * the `simulation` Thing's description gives with `rel` `edit-media`, `sample_image`, with the
 * file's name as the query's `name` (P1.25). No element of a panel uploads a file, so the tab has
 * its own control beside the simulation's panel. The service knows a PNG, a JPEG or a TIFF by
 * what it holds, and answers with what `sample_image` then shows; or with a problem, 422 for a
 * file that isn't such a picture, or is too large.
 *
 * The client sends the bytes as a call's body (P2.22), to the link resolved as it resolves every
 * form: with the service's token on the lab's network, as every call goes, and with no time limit,
 * since a large picture takes its time over a slow network.
 */
import { ApiError, type Client, type ThingDescription, type ValueOf } from '../../api'
import { lastSegment, resolve } from '../../api/td'

/** The link relation of the Thing's upload. */
export const EDIT_MEDIA = 'edit-media'

/** What the upload's link is to: the property that shows the picture laid. */
export const SAMPLE_IMAGE = 'sample_image'

/** The kinds of file the service takes, as a file chooser is told: their types and endings. */
export const PICTURE_FILES = 'image/png,image/jpeg,image/tiff,.png,.jpg,.jpeg,.tif,.tiff'

/** What the slide shows of the picture laid on it, as `sample_image` gives it. */
export type PictureInfo = NonNullable<ValueOf<'simulation', 'sample_image'>>

/** A picture's file, as a file chooser gives it: its bytes, its type and its name. */
export interface PictureFile extends Blob {
  readonly name: string
}

/** The href of `td`'s upload: its link of `rel` `edit-media` to `sample_image`, if it has one. */
export function uploadHref(td: ThingDescription | undefined): string | undefined {
  return td?.links?.find(
    (link) => link.rel === EDIT_MEDIA && lastSegment(link.href) === SAMPLE_IMAGE,
  )?.href
}

/** Where the picture named `name` is PUT: `href` resolved as `client` resolves forms. */
export function uploadUrl(client: Client, href: string, name: string): URL {
  const url = resolve(href, client.root)
  url.searchParams.set('name', name)
  return url
}

/** Whether `value` is what `sample_image` shows of a picture. */
export function isPictureInfo(value: unknown): value is PictureInfo {
  if (typeof value !== 'object' || value === null) return false
  const { name, width, height, uploaded } = value as Record<string, unknown>
  return (
    (name === undefined || name === null || typeof name === 'string') &&
    typeof width === 'number' &&
    typeof height === 'number' &&
    typeof uploaded === 'boolean'
  )
}

/**
 * Lays `file` on the slide, through the upload at `href`: what the slide shows of it. It throws an
 * `ApiError` for an answer that isn't a success, with the service's words, and for none. One the
 * service refuses for want of its token waits for the token, as every call does, and goes again.
 */
export async function uploadPicture(
  client: Client,
  href: string,
  file: PictureFile,
  { signal }: { signal?: AbortSignal } = {},
): Promise<PictureInfo> {
  const url = uploadUrl(client, href, file.name)
  // The file's own type, or bytes of none: the client says so as it sends a blob.
  return client.call(url, { method: 'PUT', bytes: file, signal, timeLimit: Infinity }, (response) =>
    pictureOf(url, response),
  )
}

/** What the slide shows, read from the upload's answer `response` from `url`. */
async function pictureOf(url: URL, response: Response): Promise<PictureInfo> {
  let answer: unknown
  try {
    answer = await response.json()
  } catch (error) {
    throw new ApiError('server', `the answer from ${url.pathname} isn’t JSON`, {
      status: response.status,
      cause: error,
    })
  }
  if (!isPictureInfo(answer)) {
    throw new ApiError('server', `the answer from ${url.pathname} isn’t a picture’s`, {
      status: response.status,
      body: answer,
    })
  }
  return answer
}

/** What the slide shows of `picture`, in words: its name, if it has one, and its size. */
export function pictureSaid(picture: PictureInfo): string {
  const size = `${picture.width} × ${picture.height} pixels`
  return picture.name === undefined || picture.name === null || picture.name === ''
    ? `The picture the camera started with, ${size}`
    : `${picture.name}, ${size}`
}
