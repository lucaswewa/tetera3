/// <reference types="vitest/config" />
// The app's build, its dev server on 5080 (plan §4.6), and its unit tests (ADR-0007). The dev
// server stands in front of the service (ADR-0022): the API under /api, and teta-wot's pages at
// the root, go on to it.
import vue from '@vitejs/plugin-vue'
import type { IncomingMessage, ServerResponse } from 'node:http'
import type { Duplex } from 'node:stream'
import { createLogger, defineConfig, type ProxyOptions } from 'vite'

/** The service: on 5000, or where TETERA_SERVICE says, as for a manual check on 5001. */
const SERVICE = process.env.TETERA_SERVICE ?? 'http://127.0.0.1:5000'

/**
 * In the end-to-end tests, the dev server is started once, and each test that needs the
 * service starts one of its own, on a port the system picks, and names its port in a cookie.
 * Each request goes to the service its cookie names, so tests running side by side don't meet,
 * and none reaches a service on 5000; without the cookie, the answer is a 502 at once.
 */
const PER_TEST = process.env.TETERA_E2E === '1'

/** The cookie that names a test's service, by its port on 127.0.0.1. */
const COOKIE = 'tetera-service'

/** The port the request's cookie names, if it names one. */
function servicePort(req: IncomingMessage): number | undefined {
  const named = new RegExp(`(?:^|;\\s*)${COOKIE}=(\\d{1,5})(?:;|$)`).exec(req.headers.cookie ?? '')
  const port = Number(named?.[1])
  return Number.isInteger(port) && port > 0 && port < 65536 ? port : undefined
}

/** The proxy's two ways on, as Vite calls them: `web(req, res, {})` and `ws(req, socket, head)`. */
interface Forwarding {
  web(req: IncomingMessage, res: ServerResponse, options?: object): void
  ws(req: IncomingMessage, socket: Duplex, head: Buffer, options?: object): void
}

/** Sends each request on to its test's service (`PER_TEST`), as the proxy's own target. */
function perTest(proxy: unknown): void {
  const forwarding = proxy as Forwarding
  const web = forwarding.web.bind(forwarding)
  const ws = forwarding.ws.bind(forwarding)
  // The proxy takes options given with a request over its own: so the target is the test's.
  forwarding.web = (req, res, options) => {
    const port = servicePort(req)
    if (port === undefined) {
      res
        .writeHead(502, { 'Content-Type': 'text/plain' })
        .end(`no ${COOKIE} cookie names a service`)
      return
    }
    web(req, res, { ...options, target: `http://127.0.0.1:${port}` })
  }
  forwarding.ws = (req, socket, head, options) => {
    const port = servicePort(req)
    if (port === undefined) {
      socket.end('HTTP/1.1 502 Bad Gateway\r\n\r\n')
      return
    }
    ws(req, socket, head, { ...options, target: `ws://127.0.0.1:${port}` })
  }
}

/** A response that streams, by its type: its head must reach the browser before its first bytes. */
const STREAM = /^\s*(?:text\/event-stream|multipart\/x-mixed-replace)\b/i

/** The proxy's event for each response the service gives, as Vite's proxy emits it. */
interface Responses {
  on(
    event: 'proxyRes',
    listener: (proxyRes: IncomingMessage, req: IncomingMessage, res: ServerResponse) => void,
  ): unknown
}

/**
 * Sends a stream's head on as it comes (P1.12's notes), and breaks the stream as its service's
 * breaks (P4.12). Vite's proxy writes a response's head with `writeHead`, which Node holds until
 * the first bytes, and doesn't flush it. A stream that sends nothing as it opens, as teta-wot's
 * streams of changes send nothing until something changes, then doesn't open in the browser
 * until it does: through the dev server, a Thing's observed properties showed only once they
 * changed. So a stream's head is written here and flushed, and the proxy's own passes, which
 * write the head only while it isn't sent, leave it.
 *
 * Nor does the proxy end an answer whose head is sent when the service's answer breaks off: it
 * pipes the one into the other, and a pipe ends only as its source ends. A stream whose service
 * stopped then stayed open, and silent, in the browser, which never followed it again (P3.15's
 * notes). So a stream's answer that closes before it is whole breaks the browser's, as the
 * service's own connection closing would break it; one that ends, ends it, as before.
 */
function flushStreams(proxy: unknown): void {
  const responses = proxy as Responses
  responses.on('proxyRes', (proxyRes, _req, res) => {
    if (res.headersSent || !STREAM.test(proxyRes.headers['content-type'] ?? '')) return
    proxyRes.once('close', () => {
      if (!proxyRes.complete) res.destroy()
    })
    const status = proxyRes.statusCode ?? 200
    if (proxyRes.statusMessage) res.writeHead(status, proxyRes.statusMessage, proxyRes.headers)
    else res.writeHead(status, proxyRes.headers)
    res.flushHeaders()
  })
}

/** Where a request goes on to the service: the API, and teta-wot's pages, which stay at the root. */
function toService(ws: boolean): ProxyOptions {
  return {
    target: SERVICE,
    ws,
    configure: (proxy) => {
      flushStreams(proxy)
      if (PER_TEST) perTest(proxy)
    },
  }
}

/**
 * The dev server's log. In the end-to-end tests a service stops on purpose, to see the client
 * come back: what the proxy says of the requests it then can't send on is no error there.
 */
const logger = createLogger()
const logError = logger.error.bind(logger)
logger.error = (message, options) => {
  if (PER_TEST && /proxy (?:socket )?error/.test(message)) return
  logError(message, options)
}

export default defineConfig({
  plugins: [vue()],
  customLogger: logger,
  server: {
    // The end-to-end tests give a port the system picked; by hand, 5080.
    port: Number(process.env.TETERA_WEB_PORT ?? 5080),
    strictPort: true,
    // Keys that begin with ^ are patterns, matched against the path and its query.
    proxy: {
      '^/api/': toService(true),
      '^/openapi\\.json(\\?|$)': toService(false),
      '^/(docs|redoc)(/|\\?|$)': toService(false),
      '^/\\.well-known/wot(/|\\?|$)': toService(false),
    },
  },
  build: {
    target: 'es2023',
    // The browsers with light-dark(), so the tokens ship as written and their reader reads what
    // ships: for older ones, lightningcss would rewrite them.
    cssTarget: ['chrome123', 'edge123', 'firefox120', 'safari17.5'],
  },
  test: {
    environment: 'happy-dom',
    include: ['src/**/*.test.ts'],
    // The tokens' tests read the stylesheets as text: Vitest empties CSS it isn't told to keep.
    css: { include: [/\.css(\?|$)/] },
  },
})
