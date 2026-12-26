// The sign-in (P2.22, ADR-0033), on a fake service on the lab's network: nothing shown on
// loopback; the dialog asking for the token, why, and where it is found; a wrong token said, the
// focus back in the field; the right one kept, the dialog gone and what waited gone on; one the
// service can't check said; the dialog that can't be sent away; another tab's token taken; and
// signing out, asked first, after which the token is asked for again.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TOKEN_KEY } from '../../api'
import { ROOT } from '../../api/testing'
import { press, until } from '../../ui/testing'
import {
  ASKED_SAID,
  REFUSED_SAID,
  SIGN_IN_TITLE,
  SIGN_OUT_LABEL,
  SIGN_OUT_QUESTION,
  TOKEN_HINT,
  UNCHECKED_TITLE,
} from './sign-in'
import { SECRET, STEP, SignInService, mountSignIn, type MountedSignIn } from './testing'

const mounted: MountedSignIn[] = []

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
})
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  vi.useRealTimers()
  document.body.innerHTML = ''
})

/** Lets the time go by, `ms` of it, and what it starts run. */
const tick = (ms = 0) => vi.advanceTimersByTimeAsync(ms)

async function open(service: SignInService): Promise<MountedSignIn> {
  const m = mountSignIn(service)
  mounted.push(m)
  await service.described()
  await tick()
  return m
}

/** The dialog shown, if one is. */
const dialog = () => document.querySelector<HTMLElement>('[role="dialog"]')
const signInDialog = () =>
  [...document.querySelectorAll<HTMLElement>('[role="dialog"]')].find(
    (d) => d.querySelector('h2')?.textContent === SIGN_IN_TITLE,
  )

/** The dialog's field, its button, and what it says. */
function parts(m: MountedSignIn) {
  const input = m.find<HTMLInputElement>('[role="dialog"] input')
  const described = (input.getAttribute('aria-describedby') ?? '')
    .split(' ')
    .map((id) => document.getElementById(id)?.textContent?.trim())
  const button = [...m.all<HTMLButtonElement>('[role="dialog"] button')].find((b) =>
    b.textContent?.includes('Sign'),
  )
  if (button === undefined) throw new Error('no button to sign in')
  return { input, described, button }
}

/** `text` typed into the dialog's field. */
function type(m: MountedSignIn, text: string) {
  const { input } = parts(m)
  input.value = text
  input.dispatchEvent(new Event('input', { bubbles: true }))
}

/** The dialog's form sent by its button, pressed as a pointer presses it, which takes the focus. */
async function send(m: MountedSignIn, text: string) {
  type(m, text)
  const { button } = parts(m)
  button.focus()
  button.click()
  await tick()
}

describe('on loopback', () => {
  it('shows nothing: the service asks for no token, and none is kept', async () => {
    const service = new SignInService({ token: null })
    const m = await open(service)
    expect(dialog()).toBeNull()
    expect(m.all('[data-sign-out]')).toHaveLength(0)
    expect(await service.client.request(new URL(STEP, ROOT))).toBe(5)
  })

  it('offers no sign-out for a token kept from another microscope', async () => {
    const service = new SignInService({ token: null, kept: 'from another microscope' })
    const m = await open(service)
    expect(service.client.token.kept.value).toBe(true)
    expect(m.all('[data-sign-out]')).toHaveLength(0)
    expect(dialog()).toBeNull()
  })
})

describe('the dialog', () => {
  it('asks for the token, says why and where it is found, and takes the focus', async () => {
    const m = await open(new SignInService())
    const shown = signInDialog()
    expect(shown?.querySelector('h2')?.textContent).toBe(SIGN_IN_TITLE)
    expect(shown?.querySelector('.ui-dialog-about')?.textContent).toBe(ASKED_SAID.missing)
    const { input, described, button } = parts(m)
    expect(input.type).toBe('password')
    expect(input.autocomplete).toBe('off')
    expect(document.querySelector(`label[for="${input.id}"]`)?.textContent).toBe('Token')
    expect(described).toEqual([TOKEN_HINT])
    expect(button.textContent?.trim()).toBe('Sign in')
    expect(button.type).toBe('submit')
    await until(() => expect(document.activeElement).toBe(input))
  })

  it('says a wrong token was refused, keeps nothing, and gives the focus back to the field', async () => {
    const service = new SignInService()
    const m = await open(service)
    await send(m, 'wrong')
    const { input, described } = parts(m)
    expect(described).toEqual([TOKEN_HINT, REFUSED_SAID])
    expect(input.getAttribute('aria-invalid')).toBe('true')
    await until(() => expect(document.activeElement).toBe(input))
    expect([service.checks, service.storage.kept.size]).toEqual([1, 0])
    expect(signInDialog()).toBeDefined()
  })

  it('keeps the token taken, closes, and lets what waited go on', async () => {
    const service = new SignInService()
    const m = await open(service)
    const waited = service.client.request(new URL(STEP, ROOT))
    await tick()
    await send(m, ` ${SECRET}\n`)
    expect(service.storage.kept.get(TOKEN_KEY)).toBe(SECRET)
    expect(await waited).toBe(5)
    expect(dialog()).toBeNull()
  })

  it('takes Enter in the field as Sign in', async () => {
    const service = new SignInService()
    const m = await open(service)
    type(m, SECRET)
    const { input } = parts(m)
    // As a browser sends a form when Enter is pressed in its field.
    input.form?.requestSubmit()
    await tick()
    expect(service.storage.kept.get(TOKEN_KEY)).toBe(SECRET)
    expect(dialog()).toBeNull()
  })

  it('says when the microscope can’t check the token, in its words if it gave any', async () => {
    const service = new SignInService()
    const m = await open(service)
    service.server.kill()
    await send(m, SECRET)
    const notice = () => m.find('[role="dialog"] [role="alert"]')
    expect(notice().textContent).toContain(UNCHECKED_TITLE)
    expect(notice().textContent).toContain('It didn’t answer. Try again once it does.')
    service.server.revive()
    service.server.routes.set('GET /api/v1/action_invocations', () =>
      Response.json({ detail: 'the invocations can’t be listed' }, { status: 500 }),
    )
    await send(m, SECRET)
    expect(notice().textContent).toContain('It said: the invocations can’t be listed')
    expect(service.storage.kept.size).toBe(0)
  })

  it('says it is signing in while the token is checked, and checks it once', async () => {
    const service = new SignInService()
    let answer: (response: Response) => void = () => undefined
    service.server.routes.set(
      'GET /api/v1/action_invocations',
      () => new Promise<Response>((resolve) => (answer = resolve)),
    )
    const m = await open(service)
    await send(m, SECRET)
    const { input, button } = parts(m)
    expect(button.textContent?.trim()).toBe('Signing in…')
    expect(input.readOnly).toBe(true)
    button.click()
    await tick()
    expect(service.checks).toBe(1)
    answer(Response.json([]))
    await tick()
    expect(dialog()).toBeNull()
  })

  it('can’t be sent away: Escape and a press beside it leave it', async () => {
    const m = await open(new SignInService())
    await until(() => expect(document.activeElement).toBe(parts(m).input))
    press(document.activeElement ?? document.body, 'Escape')
    await tick()
    document
      .querySelector('.ui-scrim')
      ?.dispatchEvent(new PointerEvent('pointerdown', { button: 0, bubbles: true }))
    await tick()
    expect(signInDialog()).toBeDefined()
  })

  it('says the token kept was refused when the service no longer takes it', async () => {
    const service = new SignInService({ kept: 'last year’s' })
    await open(service)
    expect(dialog()).toBeNull()
    void service.client.request(new URL(STEP, ROOT))
    await tick()
    expect(signInDialog()?.querySelector('.ui-dialog-about')?.textContent).toBe(ASKED_SAID.refused)
    expect(service.storage.kept.size).toBe(0)
  })

  it('closes once another tab is given the token', async () => {
    const service = new SignInService()
    await open(service)
    expect(signInDialog()).toBeDefined()
    service.otherTab(SECRET)
    await tick()
    expect(dialog()).toBeNull()
  })
})

describe('signing out', () => {
  it('is offered only while the browser is signed in to a service that asks for the token', async () => {
    const m = await open(new SignInService({ kept: SECRET }))
    const button = m.find<HTMLButtonElement>('[data-sign-out]')
    expect(button.getAttribute('aria-label')).toBe(SIGN_OUT_LABEL)
    expect(dialog()).toBeNull()
  })

  it('asks first, and does nothing on Cancel', async () => {
    const service = new SignInService({ kept: SECRET })
    const m = await open(service)
    m.find<HTMLButtonElement>('[data-sign-out]').click()
    await tick()
    expect(dialog()?.querySelector('.ui-dialog-about')?.textContent).toBe(SIGN_OUT_QUESTION)
    const cancel = [...m.all<HTMLButtonElement>('[role="dialog"] button')].find(
      (b) => b.textContent?.trim() === 'Cancel',
    )
    cancel?.click()
    await tick()
    expect(dialog()).toBeNull()
    expect(service.storage.kept.get(TOKEN_KEY)).toBe(SECRET)
  })

  it('forgets the token, and the dialog asks for it again', async () => {
    const service = new SignInService({ kept: SECRET })
    const m = await open(service)
    m.find<HTMLButtonElement>('[data-sign-out]').click()
    await tick()
    const signOut = [...m.all<HTMLButtonElement>('[role="dialog"] button')].find(
      (b) => b.textContent?.trim() === 'Sign out',
    )
    signOut?.click()
    await tick()
    expect(service.storage.kept.size).toBe(0)
    expect(m.all('[data-sign-out]')).toHaveLength(0)
    const shown = signInDialog()
    expect(shown?.querySelector('.ui-dialog-about')?.textContent).toBe(ASKED_SAID['signed-out'])
    await until(() => expect(document.activeElement).toBe(parts(m).input))
  })

  it('follows another tab that signs out', async () => {
    const service = new SignInService({ kept: SECRET })
    const m = await open(service)
    service.otherTab(undefined)
    await tick()
    expect(m.all('[data-sign-out]')).toHaveLength(0)
    expect(signInDialog()?.querySelector('.ui-dialog-about')?.textContent).toBe(
      ASKED_SAID['signed-out'],
    )
  })
})
