// @vitest-environment node
// The Thing Descriptions' forms and links (ADR-0022): found by their operation, and resolved
// against the client's root, never against the description's `base`; and the Thing's own socket,
// its path taken on the root's origin.
import { describe, expect, it } from 'vitest'
import { describeThing } from './testing'
import {
  expand,
  findForm,
  findLink,
  findSocketForm,
  lastSegment,
  linkNames,
  mediaType,
  resolve,
  socketUrl,
} from './td'

const stage = describeThing(
  'stage',
  {
    properties: { position: { type: 'object', observable: true, readOnly: true } },
    actions: { move: { input: { type: 'object' } } },
    events: { arrived: { data: { type: 'object' } } },
    streams: ['preview'],
    binary: { frames: { type: 'object' } },
  },
  // Through Vite's proxy, the base is Vite's origin.
  { origin: 'http://127.0.0.1:5080', socket: true },
)
const root = new URL('http://127.0.0.1:5000/api/v1/')

describe('findForm', () => {
  it('finds the HTTP form for an operation, and the SSE one only when asked', () => {
    const forms = stage.properties!.position!.forms
    expect(findForm(forms, 'readproperty')?.href).toBe('/api/v1/stage/position')
    expect(findForm(forms, 'observeproperty', { sse: true })?.subprotocol).toBe('sse')
    // Not the WebSocket's form, which observes too, nor the SSE one unasked.
    expect(findForm(forms, 'observeproperty')).toBeUndefined()
    expect(findForm(forms, 'writeproperty')).toBeUndefined()
    expect(findForm(undefined, 'readproperty')).toBeUndefined()
  })

  it('finds the Thing’s own forms', () => {
    expect(findForm(stage.forms, 'observeallproperties', { sse: true })?.href).toBe(
      '/api/v1/stage/properties',
    )
    expect(findForm(stage.forms, 'subscribeallevents', { sse: true })?.href).toBe(
      '/api/v1/stage/events',
    )
    expect(findForm(stage.forms, 'readallproperties')?.op).toEqual(['readallproperties'])
  })
})

describe('the Thing’s socket', () => {
  it('is found by its operation, a property’s or an event’s, and no other form', () => {
    const position = stage.properties!.position!.forms
    expect(findSocketForm(position, 'observeproperty')?.href).toBe(
      'ws://127.0.0.1:5080/api/v1/stage/ws',
    )
    expect(findSocketForm(stage.events!.arrived!.forms, 'subscribeevent')?.href).toBe(
      'ws://127.0.0.1:5080/api/v1/stage/ws',
    )
    expect(findSocketForm(position, 'readproperty')).toBeUndefined()
    expect(findSocketForm(stage.actions!.move!.forms, 'invokeaction')).toBeUndefined()
    expect(findSocketForm(undefined, 'observeproperty')).toBeUndefined()
  })

  it('is its path on the root’s origin, as the host it names is the one it was asked under', () => {
    const href = findSocketForm(stage.properties!.position!.forms, 'observeproperty')!.href
    expect(socketUrl(href, root).href).toBe('ws://127.0.0.1:5000/api/v1/stage/ws')
    expect(socketUrl(href, new URL('https://lab.example/api/v1/')).href).toBe(
      'wss://lab.example/api/v1/stage/ws',
    )
    expect(socketUrl('/api/v1/stage/ws?x=1', root).href).toBe(
      'ws://127.0.0.1:5000/api/v1/stage/ws?x=1',
    )
  })
})

describe('resolve', () => {
  it('resolves a form’s path against the client’s root, not the description’s base', () => {
    const form = findForm(stage.properties!.position!.forms, 'readproperty')!
    expect(stage.base).toBe('http://127.0.0.1:5080/')
    expect(resolve(form.href, root).href).toBe('http://127.0.0.1:5000/api/v1/stage/position')
  })

  it('expands a template’s variables, encoded, and leaves unknown ones', () => {
    const form = findForm(stage.actions!.move!.forms, 'queryaction')!
    expect(resolve(form.href, root, { id: 'a/b c' }).pathname).toBe(
      '/api/v1/action_invocations/a%2Fb%20c',
    )
    expect(expand('/x/{id}/{other}', { id: '1' })).toBe('/x/1/{other}')
  })
})

describe('links', () => {
  it('finds a stream by its media type and name', () => {
    expect(findLink(stage, 'multipart/x-mixed-replace', 'preview')?.href).toBe(
      '/api/v1/stage/preview',
    )
    expect(findLink(stage, 'multipart/x-mixed-replace', 'viewer')).toBeUndefined()
    expect(
      findLink(stage, 'application/octet-stream', 'frames', { subprotocol: 'websocket' }),
    ).toMatchObject({ parameters: { type: 'object' } })
    expect(linkNames(stage, 'multipart/x-mixed-replace')).toEqual(['preview'])
  })

  it('reads media types and names as teta-wot writes them', () => {
    expect(mediaType('Multipart/X-Mixed-Replace; boundary=frame')).toBe('multipart/x-mixed-replace')
    expect(mediaType(undefined)).toBe('')
    expect(lastSegment('/api/v1/camera/preview/')).toBe('preview')
    expect(lastSegment('http://h/api/v1/camera/a%20b?x=1')).toBe('a b')
  })
})
