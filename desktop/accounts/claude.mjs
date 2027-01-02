// The official Claude Platform CLI owns OAuth, including its browser and
// callback. Never inspect Claude Code credentials or the user's ant profile.
import { execFile } from 'node:child_process'
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { promisify } from 'node:util'
import { ChannelError, requireValue } from './channel.mjs'

const execute = promisify(execFile)
const errorMessage =
  'Claude Platform could not authorize this channel. Check the browser and your API workspace, then sign in again.'
const baseUrl = 'https://api.anthropic.com/v1'
const permissions = { mode: 0o700, recursive: true }
export async function cleanClaude(userData) {
  const root = join(userData, 'auth-temp')
  await mkdir(root, permissions)
  // Remove only our private staging folders after a previous crash.
  for (const name of await readdir(root))
    if (/^ant-[a-zA-Z0-9]{6}$/.test(name))
      await rm(join(root, name), { recursive: true, force: true })
}

export async function claude({ userData, resourcesPath, signal, account, action, run = execute }) {
  const exe = join(resourcesPath, 'bin', process.platform === 'win32' ? 'ant.exe' : 'ant')
  const root = join(userData, 'auth-temp')
  await mkdir(root, permissions)
  const dir = await mkdtemp(join(root, 'ant-'))
  const env = { ANTHROPIC_CONFIG_DIR: dir }
  for (const k of [
    'PATH',
    'HOME',
    'USER',
    'USERPROFILE',
    'SYSTEMROOT',
    'WINDIR',
    'LOCALAPPDATA',
    'APPDATA',
    'TEMP',
    'TMP',
    'TMPDIR',
    'LANG',
  ])
    if (process.env[k]) env[k] = process.env[k]
  const config = join(dir, 'configs', 'kea.json')
  const credentials = join(dir, 'credentials', 'kea.json')
  const options = {
    cwd: dir,
    env,
    windowsHide: true,
    signal,
    timeout: action === 'login' ? 320000 : 30000,
    maxBuffer: 512 * 1024,
  }
  const invoke = async (...args) => {
    // The CLI waits on either a browser callback or a manual code. A closed
    // stdin deliberately leaves only the browser route active.
    const result = run(exe, ['auth', ...args, '--profile', 'kea'], options)
    result.child?.stdin?.end()
    return result
  }
  try {
    if (action === 'login') {
      await invoke('login', '--scope', 'user:profile user:inference')
    } else {
      await mkdir(join(dir, 'configs'), permissions)
      await mkdir(join(dir, 'credentials'), permissions)
      await writeFile(config, account.profile, { mode: 0o600, flag: 'wx' })
      await writeFile(credentials, account.credentials, { mode: 0o600, flag: 'wx' })
    }
    if (action === 'logout') {
      const result = await invoke('logout')
      requireValue(!result.stderr?.includes('could not revoke'), errorMessage)
      return
    }
    const result = await invoke('print-credentials', '--access-token')
    const secret = result.stdout.trim()
    const profile = await readFile(config, 'utf8')
    const credentialsData = await readFile(credentials, 'utf8')
    const info = JSON.parse(profile)
    const data = JSON.parse(credentialsData)
    const expires = Number(data.expires_at) * 1000
    requireValue(
      info.authentication?.type === 'user_oauth' &&
        !info.authentication.credentials_path &&
        (!info.base_url || info.base_url === 'https://api.anthropic.com') &&
        secret &&
        data.access_token === secret &&
        Number.isFinite(expires) &&
        expires > Date.now(),
      errorMessage,
    )
    return {
      ...account,
      secret,
      expires,
      profile,
      credentials: credentialsData,
      baseUrl,
      provider: 'claude-platform',
    }
  } catch {
    throw new ChannelError(errorMessage)
  } finally {
    await rm(dir, { recursive: true, force: true })
  }
}
