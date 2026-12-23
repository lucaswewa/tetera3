// Where a live image's frames come from: the Thing's binary WebSocket if its description has one,
// the one named or else its first; its MJPEG stream otherwise, or when told; one alone when told;
// and none from a Thing that isn't described, or has neither.
import { describe, expect, it } from 'vitest'
import { Client } from '../../api'
import { ROOT, describeThing, fakeServer } from '../../api/testing'
import { MJPEG_STREAM, PREVIEW, socketNames, streamAt, type StreamChoice } from './source'
import { previewThing } from './testing'

const client = new Client({ root: ROOT, fetch: fakeServer().fetch })
const auto: StreamChoice = { source: 'auto', stream: MJPEG_STREAM }
const found = (td: ReturnType<typeof describeThing> | undefined, choice: StreamChoice = auto) => {
  const at = streamAt(client, PREVIEW, td, choice)
  return at === undefined ? undefined : `${at.kind} ${at.url.href}`
}

describe('a live image’s stream', () => {
  it('is the preview’s MJPEG stream when it has no WebSocket', () => {
    expect([PREVIEW, MJPEG_STREAM]).toEqual(['preview', 'mjpeg_stream'])
    const td = describeThing(PREVIEW, previewThing())
    expect(found(td)).toBe('mjpeg http://tetera.test/api/v1/preview/mjpeg_stream')
    expect(found(td, { ...auto, stream: 'lores_mjpeg_stream' })).toBe(
      'mjpeg http://tetera.test/api/v1/preview/lores_mjpeg_stream',
    )
  })

  it('is its WebSocket when it has one: its first, or the one named', () => {
    const td = describeThing(PREVIEW, previewThing({ sockets: ['stream', 'raw'] }))
    expect(socketNames(td), 'in the description’s order').toEqual(['stream', 'raw'])
    expect(found(td)).toBe('socket ws://tetera.test/api/v1/preview/stream')
    expect(found(td, { ...auto, socket: 'raw' })).toBe('socket ws://tetera.test/api/v1/preview/raw')
    expect(found(td, { ...auto, source: 'socket', socket: 'stream' })).toBe(
      'socket ws://tetera.test/api/v1/preview/stream',
    )
  })

  it('is its MJPEG stream when told, or when it lacks the WebSocket named', () => {
    const td = describeThing(PREVIEW, previewThing({ sockets: ['stream'] }))
    expect(found(td, { ...auto, source: 'mjpeg' })).toBe(
      'mjpeg http://tetera.test/api/v1/preview/mjpeg_stream',
    )
    expect(found(td, { ...auto, socket: 'nothing' })).toBe(
      'mjpeg http://tetera.test/api/v1/preview/mjpeg_stream',
    )
  })

  it('is none when the one it is told to take isn’t there', () => {
    const plain = describeThing(PREVIEW, previewThing())
    expect(found(plain, { ...auto, source: 'socket' })).toBeUndefined()
    expect(found(plain, { ...auto, stream: 'nothing' })).toBeUndefined()
    const socketOnly = describeThing(PREVIEW, previewThing({ streams: [], sockets: ['stream'] }))
    expect(found(socketOnly, { ...auto, source: 'mjpeg' })).toBeUndefined()
    expect(found(socketOnly)).toBe('socket ws://tetera.test/api/v1/preview/stream')
  })

  it('is none for a Thing that isn’t described, or has no stream', () => {
    expect(found(undefined)).toBeUndefined()
    expect(found(describeThing(PREVIEW, {}))).toBeUndefined()
  })

  it('is no WebSocket of another kind: only binary links over a WebSocket count', () => {
    const td = describeThing(PREVIEW, previewThing())
    const links = [
      ...(td.links ?? []),
      { href: '/api/v1/preview/frames', rel: 'alternate', type: 'application/octet-stream' },
    ]
    expect(socketNames({ ...td, links })).toEqual([])
    expect(found({ ...td, links })).toBe('mjpeg http://tetera.test/api/v1/preview/mjpeg_stream')
  })
})
