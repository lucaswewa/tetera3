/**
 * One error for every way a call to the service fails (ADR-0022): no answer, the time limit,
 * the caller's abort, or an answer that isn't a success, in each of teta-wot's shapes:
 *
 * - `{"detail": "…"}`, for what isn't there, or can't be done now; and a 401's, `Not
 *   authenticated`, when the service asks for its token (ADR-0033);
 * - a 422's list, `{"detail": [{"loc": ["body", "x"], "msg": "…", "type": "…"}]}`, from the
 *   server's checks of a value or an input;
 * - problem details, `{"type", "title", "status", "detail", "instance"}`: a property's fault,
 *   the instrument's lock taken (`GlobalLockBusyError`), and a route's problem, typed by its
 *   kind (ADR-0021);
 * - plain text, from Vite's proxy, or a route beside the Things'.
 *
 * An action that ends in `error`, or is cancelled by anyone but its caller, is one too.
 */
import type { components } from './generated/schema'

/** What went wrong. */
export type ApiErrorKind =
  /** No answer: the service couldn't be reached, or the connection broke. */
  | 'network'
  /** No answer within the call's time limit. */
  | 'timeout'
  /** The caller gave up. */
  | 'aborted'
  /** A 422: the value or the input refused, with the fields named. */
  | 'invalid'
  /** A 401: the service asks for its token, or refused the one given (ADR-0033). */
  | 'unauthenticated'
  /** Another answer of 4xx: not there, not allowed, or not now. */
  | 'refused'
  /** The instrument's lock is taken: a 409, or an action that ended for it. */
  | 'busy'
  /** An answer of 5xx: the service's fault. */
  | 'server'
  /** An action that ended in `error`. */
  | 'failed'
  /** An action cancelled, not by its caller. */
  | 'cancelled'

/** ADR-0021's kinds of error: they lead an action's failure, and type a route's problem. */
export const REASONS = [
  'invalid_argument',
  'not_found',
  'busy',
  'hardware',
  'timeout',
  'cancelled',
  'internal',
] as const

/** One of ADR-0021's kinds of error. */
export type Reason = (typeof REASONS)[number]

/** A field a 422 refused: where in the body, empty for the whole value; why; and the check. */
export interface RefusedField {
  readonly path: readonly (string | number)[]
  readonly message: string
  readonly type: string
}

/** What an `ApiError` holds beyond its kind and message. */
export interface ApiErrorParts {
  status?: number | undefined
  reason?: Reason | undefined
  fields?: readonly RefusedField[] | undefined
  body?: unknown
  cause?: unknown
}

/** A call that failed, however it failed. Its message is the server's own words, if it gave any. */
export class ApiError extends Error {
  /** What went wrong. */
  readonly kind: ApiErrorKind
  /** The answer's status, or the failed action's problem's. */
  readonly status: number | undefined
  /** ADR-0021's kind of error, when the server said it. */
  readonly reason: Reason | undefined
  /** The fields a 422 refused. */
  readonly fields: readonly RefusedField[]
  /** The answer's body as the server gave it, JSON read, or the ended invocation. */
  readonly body: unknown

  constructor(kind: ApiErrorKind, message: string, parts: ApiErrorParts = {}) {
    super(message, parts.cause === undefined ? undefined : { cause: parts.cause })
    this.name = 'ApiError'
    this.kind = kind
    this.status = parts.status
    this.reason = parts.reason
    this.fields = parts.fields ?? []
    this.body = parts.body
  }

  /** Whether trying again may help: no answer, or the service's fault. */
  get transient(): boolean {
    return this.kind === 'network' || this.kind === 'timeout' || this.kind === 'server'
  }
}

/** The title teta-wot gives the problem of the instrument's lock taken. */
export const BUSY_TITLE = 'GlobalLockBusyError'

/** The title teta-wot gives the problem of an invocation cancelled. */
export const CANCELLED_TITLE = 'InvocationCancelledError'

type Problem = components['schemas']['ProblemDetails']

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function isReason(word: string | undefined): word is Reason {
  return word !== undefined && (REASONS as readonly string[]).includes(word)
}

/** The fields of a 422's list, without the first step of each place when it is `body`. */
function refusedFields(body: unknown): RefusedField[] {
  if (!isRecord(body) || !Array.isArray(body.detail)) return []
  return body.detail.filter(isRecord).map((item) => {
    const place: unknown[] = Array.isArray(item.loc) ? item.loc : []
    const path = place.filter((p): p is string | number => ['string', 'number'].includes(typeof p))
    return {
      path: ['body', 'path', 'query'].includes(path[0] as string) ? path.slice(1) : path,
      // A device's refusal comes as the checks' "Value error, …": its own words are enough.
      message: typeof item.msg === 'string' ? item.msg.replace(/^Value error, /, '') : '',
      type: typeof item.type === 'string' ? item.type : '',
    }
  })
}

/** A field's path as people read it: `rows[2].x`. */
export function fieldName(path: readonly (string | number)[]): string {
  return path.reduce<string>(
    (text, step) =>
      typeof step === 'number' ? `${text}[${step}]` : text ? `${text}.${step}` : step,
    '',
  )
}

/** The server's words in `body`, whatever its shape; empty if it gave none. */
function said(body: unknown, fields: readonly RefusedField[]): string {
  if (typeof body === 'string') return body.trim()
  if (fields.length > 0) {
    return fields
      .map((field) => (field.path.length > 0 ? `${fieldName(field.path)}: ` : '') + field.message)
      .join('; ')
  }
  if (!isRecord(body)) return ''
  for (const key of ['detail', 'title', 'error']) {
    const text = body[key]
    if (typeof text === 'string' && text !== '') return text
  }
  return ''
}

/**
 * ADR-0021's kind of error in an answer: the word leading its message, as in `busy: …`, or the
 * anchor of a route's problem type, as in `…#busy`; for teta-wot's own problems, their title's.
 */
function reasonOf(message: string, body: unknown): Reason | undefined {
  const lead = /^([a-z_]+): /.exec(message)?.[1]
  if (isReason(lead)) return lead
  if (!isRecord(body)) return undefined
  const anchor = typeof body.type === 'string' ? /#([a-z_]+)$/.exec(body.type)?.[1] : undefined
  if (isReason(anchor)) return anchor
  if (body.title === BUSY_TITLE) return 'busy'
  if (body.title === CANCELLED_TITLE) return 'cancelled'
  return undefined
}

/** The error for an answer of `status` that isn't a success: its `body`, JSON read, or text. */
export function answered(status: number, body: unknown): ApiError {
  const fields = refusedFields(body)
  const message = said(body, fields) || `the service answered ${status}`
  const reason = reasonOf(message, body)
  const kind: ApiErrorKind =
    status === 422
      ? 'invalid'
      : status === 401
        ? 'unauthenticated'
        : status === 409 && reason === 'busy'
          ? 'busy'
          : status < 500
            ? 'refused'
            : 'server'
  return new ApiError(kind, message, { status, reason, fields, body })
}

/** The error for `response`, which isn't a success: its body read as JSON, else as text. */
export async function fromResponse(response: Response): Promise<ApiError> {
  const text = await response.text().catch(() => '')
  let body: unknown = text === '' ? undefined : text
  try {
    body = JSON.parse(text)
  } catch {
    // Not JSON: the text is what the server said.
  }
  return answered(response.status, body)
}

const UNANSWERED = {
  network: "the service couldn't be reached",
  timeout: 'the service gave no answer in time',
  aborted: 'the call was given up',
} as const

/** The error for a call that had no answer: why, and what was thrown. */
export function unanswered(why: keyof typeof UNANSWERED, cause?: unknown): ApiError {
  return new ApiError(why, UNANSWERED[why], { cause })
}

/** An invocation as far as its end needs: its status, and its problem if it failed. */
export interface Ended {
  readonly status: string
  readonly error?: Problem | null | undefined
}

/**
 * The error for an invocation that ended other than `completed`: `cancelled`; `busy` when the
 * instrument's lock was taken; else `failed`, with its problem's words and kind.
 */
export function ended(invocation: Ended): ApiError {
  if (invocation.status === 'cancelled') {
    return new ApiError('cancelled', 'the action was cancelled', {
      reason: 'cancelled',
      body: invocation,
    })
  }
  const problem: Problem = invocation.error ?? {}
  const message = problem.detail || problem.title || 'the action failed'
  const reason = reasonOf(message, problem)
  return new ApiError(reason === 'busy' ? 'busy' : 'failed', message, {
    status: problem.status ?? undefined,
    reason,
    body: invocation,
  })
}

/** What failed, in the server's words, or the thrown error's. */
export function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}
