// Sign in with ChatGPT for open-source agents. The WebView receives neither
// the redirect URL nor tokens. Bind the loopback listener before browser launch.
import { createServer } from 'node:http'
import { createHash, createPublicKey, randomBytes, timingSafeEqual, verify } from 'node:crypto'
import { ChannelError, requireValue } from './channel.mjs'

const issuer = 'https://auth.openai.com'
export const planApi = 'https://api.openai.com/v1'
const scope = 'chatgpt.tokens.use.direct'
const dynamic = 'dynamic_agent_client'
export class ChatGPTReconnect extends ChannelError {
  constructor(issue) {
    super(
      issue === 'consent'
        ? 'ChatGPT sign-in succeeded. Enable token sharing for Kea in ChatGPT, then reconnect this account.'
        : issue === 'registration'
          ? 'ChatGPT no longer recognizes this device. Reconnect this account to register it again.'
          : 'ChatGPT sign-in expired. Reconnect this account in Settings.',
    )
    this.issue = issue
  }
}
const validClient = (value) =>
  typeof value === 'string' && /^[a-zA-Z0-9._:-]{1,256}$/.test(value) && value !== dynamic
const denied = 'Could not contact ChatGPT. Check your connection and try again.'
const retry = 'ChatGPT authorization could not be verified. Try signing in again.'
const random = () => randomBytes(32).toString('base64url')

function equal(left, right) {
  const a = Buffer.from(left || ''),
    b = Buffer.from(right || '')
  return a.length === b.length && timingSafeEqual(a, b)
}
function trusted(url) {
  const u = URL.parse(url)
  requireValue(u?.origin === issuer && !u.username && !u.password, retry)
  return u.href
}
async function request(fetcher, url, signal, params, empty = false) {
  const response = await fetcher(trusted(url), {
    redirect: 'error',
    cache: 'no-store',
    signal: AbortSignal.any([signal, AbortSignal.timeout(25000)]),
    ...(params ? { method: 'POST', body: new URLSearchParams(params) } : {}),
  })
  if (!response.ok && [400, 401, 403].includes(response.status) && params?.grant_type) {
    const data = await response.json().catch(() => null)
    const code = data?.error?.code || data?.error
    if (code === 'invalid_client') throw new ChatGPTReconnect('registration')
    if (
      params.grant_type === 'refresh_token' &&
      ['invalid_grant', 'invalid_token', 'access_denied', 'token_expired'].includes(code)
    )
      throw new ChatGPTReconnect('expired')
  }
  if (response.status === 403 && !params)
    throw new ChannelError(
      'Access to ChatGPT’s public verification service was denied (403). Check your network and sign in again, or choose another channel.',
    )
  requireValue(response.ok, response.status >= 500 ? denied : retry)
  if (empty) return
  const body = await response.text()
  requireValue(body.length < 1024 * 1024, retry)
  return JSON.parse(body)
}
async function metadata(fetcher, signal) {
  const info = await request(fetcher, issuer + '/.well-known/openid-configuration', signal)
  requireValue(info.issuer === issuer, retry)
  return info
}
async function identity(token, client, nonce, fetcher, signal) {
  const parts = token.split('.')
  requireValue(parts.length === 3 && parts.every((part) => /^[a-zA-Z0-9_-]+$/.test(part)), retry)
  const header = JSON.parse(Buffer.from(parts[0], 'base64url'))
  const info = await metadata(fetcher, signal)
  const keys = await request(fetcher, info.jwks_uri, signal)
  const jwk = keys.keys.find(
    (k) =>
      k.kid === header.kid &&
      k.kty === 'RSA' &&
      (!k.use || k.use === 'sig') &&
      (!k.alg || k.alg === header.alg),
  )
  requireValue(header.alg === 'RS256' && typeof header.kid === 'string' && header.kid && jwk, retry)
  const key = createPublicKey({ key: jwk, format: 'jwk' })
  requireValue(
    verify(
      'RSA-SHA256',
      Buffer.from(parts[0] + '.' + parts[1]),
      key,
      Buffer.from(parts[2], 'base64url'),
    ),
    retry,
  )
  const claims = JSON.parse(Buffer.from(parts[1], 'base64url'))
  const aud = [claims.aud].flat()
  const now = Date.now() / 1000
  requireValue(
    claims.iss === issuer &&
      equal(claims.nonce, nonce) &&
      aud.includes(client) &&
      (aud.length === 1 || claims.azp === client) &&
      (!claims.azp || claims.azp === client) &&
      Number.isFinite(claims.exp) &&
      claims.exp >= now - 60 &&
      !(claims.nbf > now + 60) &&
      typeof claims.sub === 'string' &&
      claims.sub,
    retry,
  )
  return claims
}
async function bind(port) {
  const server = createServer({ requestTimeout: 10000, headersTimeout: 8000 })
  await new Promise((resolve, reject) => {
    server.once('error', reject)
    server.listen(port, '127.0.0.1', resolve)
  })
  return server
}
function checkedToken(token, priorScopes) {
  const scopes = token.scope?.split(/\s+/) ?? priorScopes
  if (!scopes?.includes(scope) || !scopes.includes('resource.invoke'))
    throw new ChatGPTReconnect('consent')
  requireValue(
    typeof token.access_token === 'string' &&
      token.access_token &&
      typeof token.refresh_token === 'string' &&
      token.refresh_token &&
      Number.isFinite(token.expires_in) &&
      token.expires_in > 0 &&
      (!token.token_type || /^Bearer$/i.test(token.token_type)),
    retry,
  )
  return {
    secret: token.access_token,
    refresh: token.refresh_token,
    expires: Date.now() + token.expires_in * 1000,
    scopes,
  }
}

export async function signInChatGPT({
  host,
  open,
  signal,
  previous,
  fetcher = fetch,
  port = 1455,
}) {
  signal.throwIfAborted()
  const known = previous?.issue === 'registration' ? null : previous?.client
  requireValue(
    typeof host === 'string' &&
      /^(?:urn:uuid:)?[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/i.test(host),
    retry,
  )
  requireValue(!known || validClient(known), retry)
  const state = random(),
    nonce = random(),
    verifier = random()
  const server = await bind(port).catch((error) => {
    if (error.code !== 'EADDRINUSE') throw error
    return bind(0)
  })
  const origin = 'http://127.0.0.1:' + server.address().port
  const redirect = origin + '/auth/callback'
  const auth = new URL(issuer + '/api/accounts/authorize')
  auth.search = new URLSearchParams({
    client_id: known || dynamic,
    response_type: 'code',
    redirect_uri: redirect,
    scope: 'openid profile email offline_access resource.invoke ' + scope,
    resource: planApi,
    state,
    nonce,
    code_challenge: createHash('sha256').update(verifier).digest('base64url'),
    code_challenge_method: 'S256',
    ext_agent_host_id: host.startsWith('urn:uuid:') ? host : 'urn:uuid:' + host,
    ...(known ? { prompt: 'select_account' } : { agent_name_hint: 'Kea' }),
  })
  const result = Promise.withResolvers()
  const abort = () =>
    result.reject(new ChannelError('Sign-in cancelled. You can reconnect from Settings.'))
  const timeout = setTimeout(abort, 300000)
  let consumed = false
  server.on('request', (req, res) => {
    res.setHeader('Content-Type', 'text/plain; charset=utf-8')
    res.setHeader('Cache-Control', 'no-store')
    res.setHeader('Referrer-Policy', 'no-referrer')
    res.setHeader('Content-Security-Policy', "default-src 'none'")
    res.setHeader('Connection', 'close')
    const url = URL.parse(req.url, origin)
    const p = url?.searchParams
    if (
      consumed ||
      req.method !== 'GET' ||
      req.headers.host !== origin.slice(7) ||
      url?.origin !== origin ||
      url.pathname !== '/auth/callback' ||
      p.getAll('state').length !== 1 ||
      !equal(p.get('state'), state)
    ) {
      res.writeHead(400).end('Invalid sign-in link. Return to Kea and try again.')
      return
    }
    consumed = true
    if (
      p.has('error') ||
      p.getAll('code').length !== 1 ||
      !p.get('code') ||
      p.getAll('client_id').length > 1
    ) {
      res.writeHead(400).end('Sign-in did not finish. Return to Kea.')
      result.reject(
        new ChannelError('ChatGPT sign-in was declined or incomplete. Sign in again when ready.'),
      )
      return
    }
    res.end('Authorization received. Return to Kea to finish connecting.')
    result.resolve({ issued: p.get('client_id'), code: p.get('code') })
  })
  let callback
  try {
    signal.throwIfAborted()
    signal.addEventListener('abort', abort, { once: true })
    const launch = Promise.resolve().then(() => open(auth.href))
    ;[callback] = await Promise.all([result.promise, launch])
  } finally {
    clearTimeout(timeout)
    signal.removeEventListener('abort', abort)
    server.close()
    server.closeIdleConnections()
    server.closeAllConnections()
  }
  const client = callback.issued || known
  requireValue(validClient(client) && (!known || known === client), retry)
  const token = await request(fetcher, issuer + '/api/accounts/oauth/token', signal, {
    grant_type: 'authorization_code',
    client_id: client,
    code: callback.code,
    code_verifier: verifier,
    redirect_uri: redirect,
    resource: planApi,
  })
  const claims = await identity(token.id_token, client, nonce, fetcher, signal)
  requireValue(
    !previous || previous.subject === claims.sub,
    'This is a different account. Add it as a new channel.',
  )
  const identityOnly = { client, subject: claims.sub, provider: 'responses', baseUrl: planApi }
  try {
    return { ...identityOnly, ...checkedToken(token), issue: null }
  } catch (error) {
    if (error instanceof ChatGPTReconnect && error.issue === 'consent')
      return { ...identityOnly, issue: error.issue }
    throw error
  }
}
export async function refreshChatGPT(account, signal, fetcher = fetch) {
  const token = await request(fetcher, issuer + '/api/accounts/oauth/token', signal, {
    grant_type: 'refresh_token',
    client_id: account.client,
    refresh_token: account.refresh,
    resource: planApi,
  })
  return {
    ...account,
    ...checkedToken({ refresh_token: account.refresh, ...token }, account.scopes),
  }
}
export async function revokeChatGPT(account, signal, fetcher = fetch) {
  if (!account.refresh) return
  const info = await metadata(fetcher, signal)
  await request(
    fetcher,
    info.revocation_endpoint,
    signal,
    {
      token: account.refresh,
      client_id: account.client,
      token_type_hint: 'refresh_token',
    },
    true,
  )
}
