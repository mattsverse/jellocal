// Renders public/og.png, the 1200x630 card shown when jellocal.com is shared, in the site's
// own fonts and colours. It needs Chrome or Chromium: set CHROME_PATH, or it tries the usual
// macOS and Linux locations.
//
//   bun scripts/og.ts

import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { rm, unlink, writeFile } from 'node:fs/promises'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'

const root = new URL('..', import.meta.url)
const file = (path: string) => new URL(path, root).href

const chrome = [
  process.env.CHROME_PATH,
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  '/Applications/Chromium.app/Contents/MacOS/Chromium',
  '/usr/bin/google-chrome',
  '/usr/bin/chromium',
].find((path): path is string => !!path && existsSync(path))
if (!chrome) throw new Error('No Chrome found; set CHROME_PATH.')

const html = `<!doctype html>
<meta charset="utf-8">
<style>
  @font-face {
    font-family: 'Display';
    src: url('${file('node_modules/@fontsource-variable/big-shoulders-display/files/big-shoulders-display-latin-wght-normal.woff2')}');
    font-weight: 100 900;
  }
  @font-face {
    font-family: 'Body';
    src: url('${file('node_modules/@fontsource-variable/archivo/files/archivo-latin-wght-normal.woff2')}');
    font-weight: 100 900;
  }
  html, body { margin: 0; width: 1200px; height: 630px; overflow: hidden; }
  body {
    position: relative;
    background: oklch(0.46 0.18 25);
    color: oklch(0.97 0.02 85);
    font-family: 'Body', sans-serif;
  }
  .copy { position: absolute; left: 72px; top: 64px; width: 560px; }
  h1 {
    margin: 0;
    font-family: 'Display', sans-serif;
    font-weight: 900;
    font-size: 104px;
    line-height: 0.88;
    text-transform: uppercase;
  }
  p { margin: 28px 0 0; font-size: 24px; line-height: 1.35; opacity: 0.88; }
  .brand {
    position: absolute; left: 72px; bottom: 56px;
    display: flex; align-items: center; gap: 14px;
    font-size: 24px; font-weight: 700;
  }
  .brand img { width: 40px; height: 40px; }
  .brand span { font-weight: 400; opacity: 0.8; }
  /* The app, letterboxed, running off the right edge. */
  .screen {
    position: absolute; left: 670px; top: 118px; width: 620px;
    padding: 22px 0; background: oklch(0.07 0 0);
    box-shadow: 0 40px 80px -30px oklch(0.1 0.05 25 / 0.6);
  }
  .screen img { display: block; width: 100%; }
</style>
<div class="copy">
  <h1>Watch your Jellyfin library, even offline.</h1>
  <p>Free for macOS, Linux and Windows.</p>
</div>
<div class="brand"><img src="${file('public/favicon.svg')}" alt="">Jellocal <span>jellocal.com</span></div>
<div class="screen"><img src="${file('public/screens/library-dark-1160.webp')}" alt=""></div>
`

const port = 9300 + Math.floor(Math.random() * 600)
const profile = fileURLToPath(new URL(`../.og-chrome-${port}`, import.meta.url))
const proc = spawn(
  chrome,
  ['--headless=new', `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`, '--allow-file-access-from-files', '--hide-scrollbars', 'about:blank'],
  { stdio: 'ignore' },
)
const exited = new Promise((resolve) => proc.once('exit', resolve))

try {
  let targets: Array<{ type: string; webSocketDebuggerUrl: string }> = []
  for (let attempt = 0; attempt < 50 && !targets.length; attempt++) {
    await sleep(100)
    targets = await fetch(`http://127.0.0.1:${port}/json`)
      .then((response) => response.json() as Promise<typeof targets>)
      .then((list) => list.filter((target) => target.type === 'page'))
      .catch(() => [])
  }
  if (!targets.length) throw new Error('Chrome did not start.')

  const ws = new WebSocket(targets[0]!.webSocketDebuggerUrl)
  await new Promise((resolve) => (ws.onopen = resolve))
  let id = 0
  const pending = new Map<number, (message: any) => void>()
  ws.onmessage = (event) => {
    const message = JSON.parse(String(event.data))
    pending.get(message.id)?.(message)
  }
  const send = (method: string, params: object = {}) =>
    new Promise<any>((resolve) => {
      pending.set(++id, resolve)
      ws.send(JSON.stringify({ id, method, params }))
    })

  await send('Emulation.setDeviceMetricsOverride', { width: 1200, height: 630, deviceScaleFactor: 1, mobile: false })
  const page = new URL(`../.og-${port}.html`, import.meta.url)
  await writeFile(page, html)
  await send('Page.enable')
  await send('Page.navigate', { url: page.href })
  // Wait for the page to load, then for its fonts and screenshot, before capturing.
  for (let attempt = 0; attempt < 100; attempt++) {
    const state = await send('Runtime.evaluate', {
      expression: "location.protocol === 'file:' && document.readyState === 'complete'",
      returnByValue: true,
    })
    if (state.result?.result?.value) break
    await sleep(50)
  }
  await send('Runtime.evaluate', {
    expression: 'Promise.all([document.fonts.ready, ...[...document.images].map((i) => i.decode())])',
    awaitPromise: true,
  })
  const shot = await send('Page.captureScreenshot', { format: 'png' })
  await writeFile(new URL('../public/og.png', import.meta.url), Buffer.from(shot.result.data, 'base64'))
  await unlink(page)
  console.log('Wrote public/og.png')
} finally {
  proc.kill()
  await exited
  await rm(profile, { recursive: true, force: true })
}
