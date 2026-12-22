// @vitest-environment node
// The client's one error (ADR-0022): each of teta-wot's shapes of failure, and ADR-0021's kinds.
import { describe, expect, it } from 'vitest'
import { ApiError, answered, ended, fieldName, fromResponse, unanswered } from './errors'

const PROBLEMS = 'https://www.tetaprecision.com/api/exceptions/index.html#teta_wot.exceptions.'
const ADR = 'https://tetera.local/docs/adr/0021-thing-names-and-api-conventions.md'

describe('an answer that is not a success', () => {
  it('is invalid for a 422, with each field named in its words', () => {
    const body = {
      detail: [
        { loc: ['body', 'rows', 2, 'x'], msg: 'Input should be a number', type: 'float_type' },
        { loc: ['body'], msg: 'Value error, the stage is out of travel', type: 'value_error' },
      ],
    }
    const error = answered(422, body)
    expect(error).toBeInstanceOf(ApiError)
    expect([error.kind, error.status, error.reason]).toEqual(['invalid', 422, undefined])
    expect(error.fields).toEqual([
      { path: ['rows', 2, 'x'], message: 'Input should be a number', type: 'float_type' },
      { path: [], message: 'the stage is out of travel', type: 'value_error' },
    ])
    expect(error.message).toBe('rows[2].x: Input should be a number; the stage is out of travel')
    expect(error.body).toBe(body)
  })

  it('is busy for the instrument’s lock, with its detail', () => {
    const body = { type: `${PROBLEMS}GlobalLockBusyError`, title: 'GlobalLockBusyError' }
    const error = answered(409, { ...body, status: 409, detail: 'busy: the stage is moving' })
    expect([error.kind, error.reason, error.message]).toEqual([
      'busy',
      'busy',
      'busy: the stage is moving',
    ])
    // A conflict that isn't the lock is a refusal.
    expect(answered(409, { detail: 'the name is taken' }).kind).toBe('refused')
  })

  it('reads ADR-0021’s kind from the word that leads its message', () => {
    const error = answered(500, { title: 'Internal', detail: 'hardware: the stage stalled' })
    expect([error.kind, error.reason]).toEqual(['server', 'hardware'])
    expect(answered(500, { detail: 'oddity: not a kind' }).reason).toBeUndefined()
  })

  it('reads a route’s kind from its problem’s type', () => {
    const body = { type: `${ADR}#not_found`, title: 'Not found', detail: 'no capture 7' }
    const error = answered(404, body)
    expect([error.kind, error.reason, error.message]).toEqual([
      'refused',
      'not_found',
      'no capture 7',
    ])
    expect(answered(503, { type: `${ADR}#cancelled`, title: 'Cancelled' }).reason).toBe('cancelled')
    expect(answered(500, { title: 'InvocationCancelledError' }).reason).toBe('cancelled')
  })

  it('is refused for another 4xx, and says the status when the server said nothing', () => {
    expect(answered(404, { detail: 'Not Found' })).toMatchObject({
      kind: 'refused',
      status: 404,
      message: 'Not Found',
    })
    // Vite's proxy answers 502 with no body when the service is down.
    expect(answered(502, undefined)).toMatchObject({
      kind: 'server',
      message: 'the service answered 502',
    })
    expect(answered(500, '  Oops\n')).toMatchObject({ kind: 'server', message: 'Oops' })
  })

  it('is read from a response: JSON if it is, else text', async () => {
    const json = new Response('{"detail":"Not Found"}', { status: 404 })
    expect(await fromResponse(json)).toMatchObject({ message: 'Not Found', status: 404 })
    const text = new Response('Bad Gateway', { status: 502 })
    expect(await fromResponse(text)).toMatchObject({ message: 'Bad Gateway', kind: 'server' })
  })
})

describe('a call with no answer', () => {
  it('says why: no answer, too late, or given up', () => {
    const cause = new TypeError('Failed to fetch')
    expect(unanswered('network', cause)).toMatchObject({ kind: 'network', cause })
    expect(unanswered('timeout').message).toBe('the service gave no answer in time')
    expect(unanswered('aborted').kind).toBe('aborted')
  })

  it('is transient, as an answer of 5xx is, and nothing else', () => {
    expect(unanswered('network').transient).toBe(true)
    expect(unanswered('timeout').transient).toBe(true)
    expect(answered(503, undefined).transient).toBe(true)
    expect(unanswered('aborted').transient).toBe(false)
    expect(answered(404, undefined).transient).toBe(false)
    expect(answered(409, { title: 'GlobalLockBusyError' }).transient).toBe(false)
  })
})

describe('an action that ended other than completed', () => {
  it('is cancelled when it was cancelled', () => {
    const invocation = { status: 'cancelled', error: null }
    expect(ended(invocation)).toMatchObject({
      kind: 'cancelled',
      reason: 'cancelled',
      body: invocation,
    })
  })

  it('is failed, with its problem’s words, status and kind', () => {
    const invocation = {
      status: 'error',
      error: { title: 'InvocationError', status: 500, detail: 'invalid_argument: x is negative' },
    }
    expect(ended(invocation)).toMatchObject({
      kind: 'failed',
      status: 500,
      reason: 'invalid_argument',
      message: 'invalid_argument: x is negative',
    })
    expect(ended({ status: 'error' }).message).toBe('the action failed')
  })

  it('is busy when the instrument’s lock was taken', () => {
    const error = ended({
      status: 'error',
      error: { title: 'GlobalLockBusyError', status: 409, detail: 'busy: a scan is running' },
    })
    expect([error.kind, error.reason, error.status]).toEqual(['busy', 'busy', 409])
  })
})

describe('fieldName', () => {
  it('writes a path as people read it', () => {
    expect(fieldName(['rows', 2, 'x'])).toBe('rows[2].x')
    expect(fieldName([0])).toBe('[0]')
    expect(fieldName([])).toBe('')
  })
})
