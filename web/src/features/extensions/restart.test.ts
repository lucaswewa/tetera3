// The service's restart, offered by the section (P2.17): what power says of it, available or not
// and why; and the restart asked for in power's two steps, a request then its confirmation with
// the request's token: a dry run said as one, a restart under way whether or not the server
// answered before it went, and a refusal thrown in power's words.
import { describe, expect, it } from 'vitest'
import { ApiError, TypedThing, consume, type ThingDescription } from '../../api'
import { invocationRecord, json } from '../../api/testing'
import { offerOf, restartService } from './restart'
import { ExtensionsService, powerActions } from './testing'

/** Power, as the fake service serves it, and the service. */
async function power(service = new ExtensionsService()) {
  const url = service.client.url('/api/v1/thing_descriptions/')
  const descriptions = (await service.client.request(url)) as Record<string, ThingDescription>
  return {
    service,
    power: new TypedThing<'power'>(consume(service.client, 'power', descriptions.power!)),
  }
}

/** The bodies of the requests to `path`, read as JSON. */
const sent = (service: ExtensionsService, path: string) =>
  service.server.requests(`POST ${path}`).map((r) => JSON.parse(r.body ?? 'null') as unknown)

describe('the restart offered', () => {
  it('says why it can’t be asked for on a server in a console, in power’s words', () => {
    expect(offerOf(powerActions('unavailable'))).toEqual({
      can: false,
      why: 'the server runs in a console, not as the service `Tetera`, which isn’t installed: restart it where it runs',
    })
  })

  it('says what it does and the commands it runs, and whether power’s dry run is on', () => {
    expect(offerOf(powerActions('available'))).toEqual({
      can: true,
      what: 'Restarts Tetera’s service: unfinished work is cancelled, and it is back in seconds',
      commands: ['powershell.exe -NoProfile -Command Restart-Service -Name Tetera'],
      dryRun: true,
    })
    const live = { ...powerActions('available'), dry_run: false }
    expect(offerOf(live)).toMatchObject({ can: true, dryRun: false })
  })

  it('is none until power’s actions are read, or when power has no restart', () => {
    expect(offerOf(undefined)).toBeUndefined()
    const none = { ...powerActions(), actions: powerActions().actions.slice(1) }
    expect(offerOf(none)).toBeUndefined()
    // An empty reason is none.
    const empty = powerActions()
    empty.actions[0]!.unavailable = ''
    expect(offerOf(empty)).toMatchObject({ can: true })
  })
})

describe('the restart asked for', () => {
  it('is requested, then confirmed with the request’s token; a dry run says so', async () => {
    const { service, power: thing } = await power()
    expect(await restartService(thing)).toEqual({
      kind: 'dry-run',
      commands: ['restart, confirmed with a1b2c3d4e5f60718293a4b5c6d7e8f90'],
    })
    expect(sent(service, '/api/v1/power/request')).toEqual([
      { action: 'restart_service', dry_run: false, force: false },
    ])
    expect(sent(service, '/api/v1/power/confirm')).toEqual([
      { token: 'a1b2c3d4e5f60718293a4b5c6d7e8f90' },
    ])
  })

  it('is under way once confirmed, whether power answers or the server goes first', async () => {
    const { service, power: thing } = await power()
    service.confirmAnswer = () =>
      json(
        invocationRecord('confirmed', 'completed', {
          thing: 'power',
          actionName: 'confirm',
          output: {
            action: 'restart_service',
            dry_run: false,
            commands: ['restart'],
            output: ['started'],
          },
        }),
        201,
      )
    expect(await restartService(thing)).toEqual({ kind: 'restarting' })
    // The server stopped before it answered.
    service.confirmAnswer = () => {
      throw new TypeError('Failed to fetch')
    }
    expect(await restartService(thing)).toEqual({ kind: 'restarting' })
  })

  it('throws a refusal in power’s words, and confirms nothing', async () => {
    const { service, power: thing } = await power()
    service.powerRefusal = 'busy: restart_service waits for the job `A scan`, running'
    const error = await restartService(thing).catch((e: unknown) => e)
    expect(error).toBeInstanceOf(ApiError)
    expect(error).toMatchObject({
      kind: 'busy',
      message: 'busy: restart_service waits for the job `A scan`, running',
    })
    expect(sent(service, '/api/v1/power/confirm')).toEqual([])
  })

  it('throws a confirmation refused, as for a token expired', async () => {
    const { service, power: thing } = await power()
    service.confirmAnswer = () =>
      json(
        invocationRecord('expired', 'error', {
          thing: 'power',
          actionName: 'confirm',
          error: {
            title: 'Error',
            status: 404,
            detail: 'not_found: no request waits for the token: request again',
            type: null,
            instance: null,
          },
        }),
        201,
      )
    await expect(restartService(thing)).rejects.toMatchObject({
      kind: 'failed',
      message: 'not_found: no request waits for the token: request again',
    })
  })

  it('throws when the request has no answer: nothing was confirmed', async () => {
    const { service, power: thing } = await power()
    service.server.kill()
    await expect(restartService(thing)).rejects.toMatchObject({ kind: 'network' })
    expect(sent(service, '/api/v1/power/confirm')).toEqual([])
  })
})
