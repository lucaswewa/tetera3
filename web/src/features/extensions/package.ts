/**
 * A package uploaded (P2.17), after Tetera's `web/src/api/uploads.ts`: a `.tetx` chosen, and its
 * bytes POSTed as they are to where the `extensions` Thing's `upload` says (P2.14), under its
 * limit. The limit is checked before a byte is sent, as a body the server refuses before reading
 * it may meet a reset connection rather than its answer. The server installs the package for the
 * next start, and answers what it installed. Or it refuses it: 422, with a problem naming the
 * guard that read it as `guard`, or the limit passed; or 409, busy, for a version whose folder is
 * kept until the next start.
 *
 * The client sends the bytes as a call's body (P2.22), with the service's token, as every call
 * goes, and with no time limit, since a large package takes its time over a slow network. Fetch
 * tells nothing of a body's progress, so none is told; an upload may be given up.
 */
import { ApiError, OCTET_STREAM, type Client } from '../../api'
import { resolve } from '../../api/td'
import type { Upload } from './extensions'

/** What an upload installed, as the server answers. */
export interface Uploaded {
  /** The extension's ID. */
  readonly id: string
  /** The version installed. */
  readonly version: string
  /** The package's SHA-256, in hex: its identity. */
  readonly sha256: string
  /** Whether anything changed: false for the same package again, with no removal to withdraw. */
  readonly changed: boolean
}

/** A package's file, as a file chooser gives it: its bytes and its name. */
export interface PackageFile extends Blob {
  readonly name: string
}

/** Whether `value` is what an upload installed. */
export function isUploaded(value: unknown): value is Uploaded {
  if (typeof value !== 'object' || value === null) return false
  const { id, version, sha256, changed } = value as Record<string, unknown>
  return (
    typeof id === 'string' &&
    typeof version === 'string' &&
    typeof sha256 === 'string' &&
    typeof changed === 'boolean'
  )
}

/** Whether `file` holds more bytes than `upload` takes. */
export function tooLarge(file: Blob, upload: Upload): boolean {
  return file.size > upload.limit
}

/** The binary units, after bytes. */
const UNITS = ['KiB', 'MiB', 'GiB', 'TiB'] as const

/** `n` bytes in words, in binary units: `131 bytes`, `1.3 MiB`, `2 GiB`. */
export function sizeSaid(n: number): string {
  if (n < 1024) return n === 1 ? '1 byte' : `${n} bytes`
  let value = n / 1024
  let unit = 0
  while (value >= 1024 && unit < UNITS.length - 1) {
    value /= 1024
    unit += 1
  }
  const shown = value < 10 ? value.toFixed(1).replace(/\.0$/, '') : Math.round(value).toString()
  return `${shown} ${UNITS[unit]}`
}

/** Where `upload`'s packages are sent: its href, resolved as `client` resolves every form. */
export function packagesUrl(client: Client, upload: Upload): URL {
  return resolve(upload.href, client.root)
}

/**
 * Sends `file`'s bytes to `upload`, and returns what the server installed. It throws an `ApiError`
 * for an answer that isn't a success, with the server's words, its body holding the `guard` that
 * refused a package; and for none. One the service refuses for want of its token waits for the
 * token, as every call does, and goes again. `signal` gives it up. The limit is the caller's to
 * check first, with `tooLarge`.
 */
export async function uploadPackage(
  client: Client,
  upload: Upload,
  file: Blob,
  { signal }: { signal?: AbortSignal } = {},
): Promise<Uploaded> {
  const url = packagesUrl(client, upload)
  return client.call(
    url,
    { method: 'POST', bytes: file, contentType: OCTET_STREAM, signal, timeLimit: Infinity },
    (response) => uploadedOf(url, response),
  )
}

/** What was installed, read from the upload's answer `response` from `url`. */
async function uploadedOf(url: URL, response: Response): Promise<Uploaded> {
  let answer: unknown
  try {
    answer = await response.json()
  } catch (error) {
    throw new ApiError('server', `the answer from ${url.pathname} isn’t JSON`, {
      status: response.status,
      cause: error,
    })
  }
  if (!isUploaded(answer)) {
    throw new ApiError('server', `the answer from ${url.pathname} isn’t what was installed`, {
      status: response.status,
      body: answer,
    })
  }
  return answer
}

/** The guard that refused a package, as its upload's problem names it; none for another error. */
export function guardOf(error: unknown): string | undefined {
  if (!(error instanceof ApiError)) return undefined
  const body: unknown = error.body
  if (typeof body !== 'object' || body === null) return undefined
  const guard = (body as Record<string, unknown>).guard
  return typeof guard === 'string' && guard !== '' ? guard : undefined
}
