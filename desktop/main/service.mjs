import { spawn } from 'node:child_process'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import { serverRoot } from './policy.mjs'

const unavailable = 'Kea could not reach its local service. Close other Kea windows and try again.'

export function runtimeEnv(resources, base = process.env, platform = process.platform) {
  const env = { ...base }
  if (platform === 'darwin') env.KEA_INPUT_HELPER = join(resources, 'bin', 'kea-input')
  if (platform === 'win32') {
    const git = join(resources, 'git')
    const path = Object.keys(env).find((key) => key.toUpperCase() === 'PATH') || 'PATH'
    env.KEA_BASH = join(git, 'bin', 'bash.exe')
    env[path] = [join(git, 'cmd'), join(git, 'bin'), join(git, 'ucrt64', 'bin'), env[path]]
      .filter(Boolean)
      .join(';')
  }
  return env
}

// The broker capability stays in the parent and its child's private input pipe.
// The Rust host watches for EOF, including when Electron dies unexpectedly.
export function localService(resources, onCrash, launch = spawn, surfaces) {
  let active
  let selected
  function connect() {
    const exe = join(resources, 'bin', process.platform === 'win32' ? 'kea.exe' : 'kea')
    const child = launch(exe, ['web', '--json', '--no-open', '--desktop'], {
      env: { ...runtimeEnv(resources), KEA_DESKTOP_SURFACE: surfaces ? '1' : '0' },
      cwd: resources,
      stdio: ['pipe', 'pipe', 'ignore'],
      windowsHide: true,
    })
    const session = { child, queue: Promise.resolve(), root: undefined }
    active = session
    const lines = createInterface({ input: child.stdout, crlfDelay: Infinity })
    lines.on('line', (line) => {
      let event
      try {
        event = JSON.parse(line)
      } catch {
        return
      }
      if (active !== session || !event) return
      if (event.kind === 'surface' && surfaces && session.root) {
        if (event.close === true) {
          surfaces.close(event.window)
        } else if (/^[0-9a-f]{32}$/.test(event.id)) {
          // Separate IDs keep a late observation out of model selection ACKs.
          const reply = (result) => {
            if (active !== session || !child.stdin.writable) return
            const message = JSON.stringify({ surfaceReply: event.id, result })
            const line =
              Buffer.byteLength(message) < 8 * 1024 * 1024 - 1
                ? message
                : JSON.stringify({
                    surfaceReply: event.id,
                    result: { error: 'Observation too large. Use observe without capture.' },
                  })
            child.stdin.write(line + '\n')
          }
          void surfaces
            .run(event.window, event.command, session.root)
            .then(reply, () => reply({ error: 'Check the page before repeating this action.' }))
        }
        return
      }
      if (
        event.kind === 'selected' &&
        typeof event.channel === 'string' &&
        typeof event.model === 'string'
      ) {
        const { channel, model } = event
        Promise.resolve()
          .then(() => selected?.({ channel, model }))
          .catch(() => {})
        return
      }
      if (!session.pending) return
      if (!session.root && event.kind === 'listening' && serverRoot(event.url)) {
        session.root = event.url
        session.pending.resolve()
      } else if (session.root && event.kind === 'updated') {
        session.pending.resolve()
      } else if (event.kind === 'rejected') {
        session.pending.reject(
          new Error('Kea could not apply these channels. Check your selection and try again.'),
        )
      } else {
        session.pending.reject(new Error(unavailable))
        void stopServer(true)
      }
    })
    session.done = new Promise((resolve) =>
      child.once('close', () => {
        resolve()
        if (active !== session) return
        active = undefined
        surfaces?.closeAll()
        session.pending?.reject(new Error(unavailable))
        if (session.root) onCrash()
      }),
    )
    const failed = () => session.pending?.reject(new Error(unavailable))
    child.on('error', failed)
    child.stdin.on('error', failed)
    child.stdout.on('error', failed)
    return session
  }

  // The protocol has ordered acknowledgements. Never let a second update
  // consume the previous response, including after a timeout or a restart.
  function sendServer(payload) {
    const session = active
    if (!session) return Promise.reject(new Error(unavailable))
    const line = JSON.stringify(payload) + '\n'
    if (Buffer.byteLength(line) > 8 * 1024 * 1024)
      return Promise.reject(new Error('Too many models. Select fewer channels and try again.'))
    const next = session.queue.then(async () => {
      if (session !== active) throw new Error(unavailable)
      const request = Promise.withResolvers()
      session.pending = request
      const timer = setTimeout(() => {
        request.reject(new Error(unavailable))
        if (active === session) void stopServer(true)
      }, 30000)
      try {
        session.child.stdin.write(line)
        await request.promise
      } finally {
        clearTimeout(timer)
        session.pending = undefined
      }
    })
    session.queue = next.catch(() => {})
    return next
  }

  async function startServer(payload) {
    const session = active || connect()
    try {
      await sendServer(payload)
      return session.root
    } catch (error) {
      if (active === session && !session.root) await stopServer()
      throw error
    }
  }

  async function stopServer(interrupted = false) {
    const session = active
    if (!session) return
    active = undefined
    surfaces?.closeAll()
    session.pending?.reject(new Error(unavailable))
    session.child.stdin.end()
    const force = setTimeout(() => session.child.kill('SIGKILL'), 5000)
    await session.done
    clearTimeout(force)
    if (interrupted && session.root && !active) onCrash()
  }

  return {
    get url() {
      return active?.root
    },
    startServer,
    sendServer,
    stopServer,
    onModelChange(handler) {
      selected = handler
    },
  }
}
