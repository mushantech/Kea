import test from 'node:test'
import assert from 'node:assert/strict'
import { createHash, generateKeyPairSync, randomUUID, sign } from 'node:crypto'
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { claude, cleanClaude } from '../claude.mjs'
import { signInChatGPT, refreshChatGPT, revokeChatGPT, planApi } from '../chatgpt.mjs'

const issuer = 'https://auth.openai.com'
const client = 'fixture-client'
const { privateKey, publicKey } = generateKeyPairSync('rsa', { modulusLength: 2048 })
const jwk = { ...publicKey.export({ format: 'jwk' }), kid: 'fixture', alg: 'RS256', use: 'sig' }
function identity(claims) {
  const jwt = [{ alg: 'RS256', kid: 'fixture' }, claims]
    .map((value) => Buffer.from(JSON.stringify(value)).toString('base64url'))
    .join('.')
  return jwt + '.' + sign('RSA-SHA256', Buffer.from(jwt), privateKey).toString('base64url')
}
function login({
  previous,
  claims = {},
  granted = true,
  cancel = false,
  redirectKeys = false,
  blocked = false,
} = {}) {
  let auth, callback
  const controller = new AbortController(),
    host = randomUUID()
  const calls = []
  async function open(address) {
    const url = new URL(address)
    auth = url.searchParams
    assert.equal(url.origin, issuer)
    assert.equal(url.pathname, '/api/accounts/authorize')
    assert.equal(auth.get('ext_agent_host_id'), 'urn:uuid:' + host)
    assert.equal(
      auth.get('client_id'),
      (previous?.issue === 'registration' ? null : previous?.client) || 'dynamic_agent_client',
    )
    assert.equal(
      auth.get('agent_name_hint'),
      previous?.client && previous?.issue !== 'registration' ? null : 'Kea',
    )
    assert.equal(auth.get('resource'), planApi)
    assert.equal(auth.get('code_challenge_method'), 'S256')
    assert.notEqual(auth.get('state'), auth.get('nonce'))
    callback = new URL(auth.get('redirect_uri'))
    assert.equal(callback.hostname, '127.0.0.1')
    assert.equal(callback.pathname, '/auth/callback')
    if (cancel) {
      controller.abort()
      return
    }
    callback.searchParams.set('state', 'wrong-state')
    assert.equal((await fetch(callback)).status, 400)
    callback.searchParams.set('state', auth.get('state'))
    callback.searchParams.set('code', randomUUID())
    if (!previous?.client || previous?.issue === 'registration')
      callback.searchParams.set('client_id', client)
    const answer = await fetch(callback)
    assert.equal(answer.status, 200)
    assert(!(await answer.text()).includes(callback.searchParams.get('code')))
  }
  async function fetcher(address, { body, redirect }) {
    const url = new URL(address)
    assert.equal(url.origin, issuer)
    assert.equal(redirect, 'error')
    calls.push(url.pathname)
    switch (url.pathname) {
      case '/.well-known/openid-configuration':
        if (blocked) return new Response('<html>Unavailable</html>', { status: 403 })
        return Response.json({
          issuer,
          jwks_uri: (redirectKeys ? 'https://example.invalid' : issuer) + '/keys',
          revocation_endpoint: issuer + '/revoke',
        })
      case '/keys':
        return Response.json({ keys: [jwk] })
      case '/api/accounts/oauth/token':
        assert.equal(body.get('client_id'), client)
        assert.equal(body.get('resource'), planApi)
        if (body.get('grant_type') === 'refresh_token') {
          assert.equal(body.get('refresh_token'), 'fixture-refresh')
          return Response.json({
            expires_in: 3600,
            access_token: randomUUID(),
            refresh_token: 'fixture-rotated',
          })
        }
        assert.equal(body.get('redirect_uri'), auth.get('redirect_uri'))
        assert.equal(body.get('code'), callback.searchParams.get('code'))
        assert.equal(
          createHash('sha256').update(body.get('code_verifier')).digest('base64url'),
          auth.get('code_challenge'),
        )
        return Response.json({
          id_token: identity({
            exp: Date.now() / 1000 + 60,
            iss: issuer,
            aud: client,
            nonce: auth.get('nonce'),
            sub: 'person',
            ...claims,
          }),
          access_token: randomUUID(),
          refresh_token: 'fixture-refresh',
          expires_in: 3600,
          scope: granted ? auth.get('scope') : 'openid',
        })
      case '/revoke':
        assert.equal(body.get('token'), 'fixture-rotated')
        return new Response('')
      default:
        assert.fail('Unexpected authorization endpoint')
    }
  }
  return {
    run: () =>
      signInChatGPT({
        host,
        open,
        fetcher,
        signal: controller.signal,
        previous,
        port: 0,
      }),
    fetcher,
    calls,
  }
}
test('ChatGPT loopback checks state, PKCE, scopes and signed identity before rotation and revocation', async () => {
  const flow = login(),
    signal = new AbortController().signal
  const first = await flow.run()
  assert.equal(first.provider, 'responses')
  assert.equal(first.subject, 'person')
  assert.equal(first.client, client)
  const second = await refreshChatGPT(first, signal, flow.fetcher)
  assert.notEqual(first.secret, second.secret)
  assert.equal(second.refresh, 'fixture-rotated')
  await revokeChatGPT(second, signal, flow.fetcher)
  assert.equal(flow.calls.at(-1), '/revoke')
  assert.equal(
    (await login({ previous: { ...first, issue: 'registration' } }).run()).client,
    first.client,
  )
  assert.equal((await login({ previous: first }).run()).subject, first.subject)
})
test('ChatGPT abort or missing consent never yields a connection', async () => {
  const cancelled = login({ cancel: true })
  await assert.rejects(cancelled.run(), /cancelled/)
  assert.deepEqual(cancelled.calls, [])
  const consent = await login({ granted: false }).run()
  assert.equal(consent.issue, 'consent')
  assert.equal(consent.client, client)
  assert.equal(consent.subject, 'person')
  assert(!consent.secret && !consent.refresh)
  assert.equal((await login({ previous: consent }).run()).issue, null)
  await assert.rejects(login({ redirectKeys: true }).run(), /verified/)
  await assert.rejects(login({ blocked: true }).run(), /403.*choose another channel/)
  for (const claims of [
    { nonce: 'other' },
    { aud: 'other' },
    { exp: 0 },
    { iss: 'https://example.invalid' },
    { aud: [client, 'another'] },
  ])
    await assert.rejects(login({ claims }).run(), /verified/)
  await assert.rejects(
    login({ previous: { client, subject: 'somebody else' } }).run(),
    /different account/,
  )
})

test('ChatGPT invalid grants require a new login, transient outages do not discard the account', async () => {
  const account = await login().run()
  for (const [code, issue] of [
    ['invalid_grant', 'expired'],
    ['invalid_client', 'registration'],
  ]) {
    await assert.rejects(
      refreshChatGPT(account, new AbortController().signal, async () =>
        Response.json({ error: code }, { status: 400 }),
      ),
      (e) => e.issue === issue,
    )
  }
  await assert.rejects(
    refreshChatGPT(
      account,
      new AbortController().signal,
      async () => new Response('', { status: 503 }),
    ),
    (e) => !e.issue && /connection/.test(e.message),
  )
})
test('Claude CLI uses only its temporary workspace and cleans up on login, refresh, logout and errors', async (t) => {
  const root = await mkdtemp(join(tmpdir(), 'kea-cli-'))
  t.after(() => rm(root, { recursive: true, force: true }))
  const options = { resourcesPath: root, userData: root, signal: new AbortController().signal }
  await cleanClaude(root)
  const profile = JSON.stringify({ authentication: { type: 'user_oauth' } })
  let token = randomUUID()
  async function run(exe, args, opts) {
    assert(exe.startsWith(join(root, 'bin')))
    assert.equal(args[0], 'auth')
    assert.deepEqual(args.slice(-2), ['--profile', 'kea'])
    const stage = opts.env.ANTHROPIC_CONFIG_DIR
    assert.equal(stage, opts.cwd)
    assert(stage.startsWith(join(root, 'auth-temp', 'ant-')))
    assert.equal(opts.env.ANTHROPIC_API_KEY, undefined)
    if (args[1] === 'login') {
      assert.deepEqual(args.slice(2, 4), ['--scope', 'user:profile user:inference'])
      for (const dir of ['configs', 'credentials']) await mkdir(join(stage, dir))
      await writeFile(join(stage, 'configs/kea.json'), profile)
      return {}
    }
    assert.equal(await readFile(join(stage, 'configs/kea.json'), 'utf8'), profile)
    if (args[1] === 'logout') return {}
    assert.deepEqual(args.slice(1, 3), ['print-credentials', '--access-token'])
    await writeFile(
      join(stage, 'credentials/kea.json'),
      JSON.stringify({ access_token: token, expires_at: Math.floor(Date.now() / 1000) + 1600 }),
    )
    return { stdout: token }
  }
  const current = await claude({ ...options, run, action: 'login' })
  assert.equal(current.secret, token)
  token = randomUUID()
  const next = await claude({ ...options, run, action: 'refresh', account: current })
  assert.equal(next.secret, token)
  assert.equal(next.provider, 'claude-platform')
  await claude({ ...options, run, action: 'logout', account: next })
  await assert.rejects(
    claude({
      ...options,
      run: async () => {
        throw Error(token)
      },
      action: 'login',
    }),
    (e) => !e.message.includes(token),
  )
  assert.deepEqual(await readdir(join(root, 'auth-temp')), [])
})
