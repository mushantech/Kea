import { homedir } from 'node:os'
import { randomUUID } from 'node:crypto'
import { evaluate } from '../quality/index.mjs'
import { localStore } from './store.mjs'
import { discoverCC, summarizeCC } from './cc-switch.mjs'
import {
  apiBase,
  ChannelError,
  limit,
  payload,
  ready,
  requireValue,
  runProbe,
  validModel,
  validate,
  withLimits,
} from './channel.mjs'
import { ChatGPTReconnect, signInChatGPT, refreshChatGPT, revokeChatGPT } from './chatgpt.mjs'
import { claude, cleanClaude } from './claude.mjs'

const connectionError = 'Could not connect. Check the channel in Settings and try again.'
const publicError = (e) => (e instanceof ChannelError ? e.message : connectionError)
const allowed = ['chat', 'messages', 'messages-bearer', 'responses']

// This explicit projection is the entire public data contract for Settings.
// API keys, authorization grants and CLI profile files never go to a renderer.
function view(c) {
  const { id, label, provider, source, models, model, discovery, reports } = c
  return {
    id,
    label,
    provider,
    source,
    models: models.map((m) => withLimits(c, m)),
    model,
    discovery,
    reports,
    baseUrl: c.baseUrl,
    issue: c.issue,
    ready: ready(c),
    hasKey: Boolean(c.secret),
  }
}
function fresh(channel) {
  return {
    id: randomUUID(),
    models: [],
    model: '',
    overrides: [],
    reports: [],
    ...channel,
  }
}
function validateLimits(params) {
  for (const value of [params.maxOutput, params.contextWindow])
    requireValue(value == null || limit(value), 'Use a positive whole number for each token limit.')
  return { maxOutput: params.maxOutput ?? null, contextWindow: params.contextWindow ?? null }
}
function migrateLimits(channel) {
  const { maxOutput, contextWindow, ...rest } = channel
  if (!rest.overrides) {
    rest.overrides =
      validModel(rest.model) && (limit(maxOutput) || limit(contextWindow))
        ? [{ id: rest.model, maxOutput: limit(maxOutput), contextWindow: limit(contextWindow) }]
        : []
  }
  return rest
}
function hints(c) {
  if (!validModel(c.model) || (c.secret && c.model.includes(c.secret))) return []
  return [{ id: c.model }]
}
function mergeReports(previous, report) {
  // A failed network attempt is not evidence that a previous quality risk
  // was resolved. Keep the last meaningful measurement alongside the failure.
  const key = (r) => [r.model, r.effort, r.mode].join('\0')
  const measured = (r) => ['pass', 'review'].includes(r.status)
  return [
    report,
    ...previous.filter((r) => key(r) !== key(report) || (!measured(report) && measured(r))),
  ].slice(0, 96)
}

export async function startAccounts(host) {
  const {
    app,
    safeStorage,
    shell,
    userData,
    resourcesPath,
    showSettings,
    showChat,
    closeSettings,
    startServer,
    sendServer,
    stopServer,
    onModelChange,
    notify,
  } = host
  const store = localStore(userData, safeStorage)
  const paths = { home: host.home ?? homedir() }
  // The roaming shell folder can be unavailable on a new Windows profile.
  // Its optional CC Switch override must not block startup or manual login.
  try {
    paths.appData = app.getPath('appData')
  } catch {}
  const probe = host.probe ?? runProbe
  // Explicitly local. A missing or old reference file must never block an import.
  async function resolve(c, ids, signal) {
    if (!ids.length) return []
    try {
      const rows = host.lookup
        ? await host.lookup(c, ids)
        : await runProbe(resourcesPath, c, null, signal, ids)
      const byId = new Map(rows.map((m) => [m.id, m]))
      return ids.map((id) => byId.get(id) ?? { id })
    } catch {
      signal?.throwIfAborted()
      return ids.map((id) => ({ id }))
    }
  }
  async function previousChannel(channel) {
    const c = migrateLimits(channel)
    if (c.issue || c.metadataVersion === 1 || !c.models?.length) return c
    const ids = c.models.map((m) => m.id)
    const references = await resolve(c, ids)
    const models = c.models.map((model, i) => {
      const ref = references[i]
      return {
        ...model,
        max_output: model.max_output || ref.max_output,
        max_output_source: model.max_output
          ? (model.max_output_source ?? 'provider')
          : ref.max_output_source,
        context_window: model.context_window || ref.context_window,
        context_window_source: model.context_window
          ? (model.context_window_source ?? 'provider')
          : ref.context_window_source,
        pricing: model.pricing ?? ref.pricing,
      }
    })
    return { ...c, models, metadataVersion: 1 }
  }
  const loginChatGPT = host.loginChatGPT ?? signInChatGPT
  const refreshPlan = host.refreshChatGPT ?? refreshChatGPT
  const revokePlan = host.revokeChatGPT ?? revokeChatGPT
  const readCC = () => discoverCC(paths)
  const idle = new Set()
  let detected = readCC()
  let state,
    locked,
    notice,
    url,
    refreshTimer,
    pending,
    operation,
    closing = false
  try {
    await cleanClaude(userData)
    state = await store.load()
    for (const [index, channel] of state.channels.entries())
      state.channels[index] = await previousChannel(channel)
    // The preview stored a global client ID in addition to each account.
    // Only the verified account's own registration can be reused.
    delete state.chatgptClient
  } catch (error) {
    locked = publicError(error)
    state = { channels: [], active: null, protection: 'failures' }
  }
  function snapshot() {
    return {
      version: app.getVersion(),
      started: Boolean(url),
      locked,
      notice,
      active: state.active,
      protection: state.protection,
      cc: summarizeCC(detected),
      channels: state.channels.map(view),
      busy: operation?.method,
    }
  }
  function channel(id) {
    const current = state.channels.find((c) => c.id === id)
    requireValue(current, 'Choose a saved channel.')
    return current
  }
  function info(message) {
    notice = message
    notify({ kind: 'notice', message })
  }
  // Commit a complete credential snapshot, then update the private host.
  // A rejected update rolls back the snapshot and never changes chat state.
  async function commit(next, { apply = false, rotated = false } = {}) {
    const old = state
    const chosen = next.channels.find((c) => c.id === next.active)
    const outgoing = apply && chosen && url ? payload(chosen, next.protection) : null
    await store.save(next)
    state = next
    if (outgoing) {
      try {
        await sendServer(outgoing)
      } catch {
        if (!rotated) {
          await store.save(old)
          state = old
        }
        throw new ChannelError(
          'The local service did not confirm this change. Reopen Kea and check the active channel.',
        )
      }
    }
    schedule()
  }
  async function put(c, options = {}) {
    validate(c)
    const channels = state.channels.some((item) => item.id === c.id)
      ? state.channels.map((item) => (item.id === c.id ? c : item))
      : [...state.channels, c]
    const active = state.active || (ready(c) ? c.id : null)
    await commit(
      {
        ...state,
        channels,
        active,
      },
      { apply: active === c.id, ...options },
    )
  }
  async function discover(c, signal) {
    validate(c)
    let items
    try {
      items = await probe(resourcesPath, c, null, signal)
    } catch {}
    signal.throwIfAborted()
    const models = items?.filter(
      (item) => validModel(item.id) && (!c.secret || !item.id.includes(c.secret)),
    )
    if (!models?.length) {
      if (c.discovery === 'listed' && c.models.length) {
        info(
          'Could not refresh models. Kept the last list. Check the endpoint or credentials and retry.',
        )
        return c
      }
      return {
        ...c,
        discovery: 'manual',
        models: await resolve(
          c,
          hints(c).map((m) => m.id),
          signal,
        ),
        metadataVersion: 1,
      }
    }
    const first =
      models.find((item) => item.id === c.model) ||
      models.find((item) => ready({ ...c, model: item.id, models: [item] })) ||
      models[0]
    return { ...c, models, model: first.id, discovery: 'listed', metadataVersion: 1 }
  }
  // Retain the per-account registration through sign-out, without saving
  // a token that has expired, been revoked or lacks plan consent.
  async function rememberAccount(c, issue) {
    const { id, label, client, subject, source, baseUrl, provider } = c
    const identity = fresh({ id, label, client, subject, source, baseUrl, provider, issue })
    const channels = state.channels.filter((item) => item.id !== id)
    channels.push(identity)
    const active = state.active === id ? null : state.active
    if (url && state.active === id) {
      await showSettings()
      await host.closeChat?.()
      await stopServer()
      url = undefined
    }
    await commit({ ...state, channels, active, launched: Boolean(active && state.launched) })
    if (issue !== 'signedOut') info(new ChatGPTReconnect(issue).message)
    notify({ kind: 'changed' })
  }
  async function renew(c, signal) {
    requireValue(!c.issue, 'Reconnect this account in Settings before using it.')
    const margin = c.source === 'claude' ? 110000 : 300000
    if (!c.expires || c.expires > Date.now() + margin) return c
    let updated
    try {
      updated =
        c.source === 'claude'
          ? await claude({ userData, resourcesPath, signal, action: 'refresh', account: c })
          : await refreshPlan(c, signal)
    } catch (error) {
      if (error instanceof ChatGPTReconnect) await rememberAccount(c, error.issue)
      throw error
    }
    // Persist a rotated token immediately. A later discovery or UI timeout
    // must never roll back a successfully renewed provider refresh token.
    await put(updated, { rotated: true })
    return updated
  }
  function schedule(delay) {
    clearTimeout(refreshTimer)
    if (closing || !url || !state.active) return
    const active = channel(state.active)
    if (!active.expires) return
    const margin = active.source === 'claude' ? 100000 : 290000
    const wait = delay ?? Math.max(10000, active.expires - Date.now() - margin)
    refreshTimer = setTimeout(
      async () => {
        if (operation) return schedule(5000)
        try {
          await invoke('renew', {})
        } catch {
          info('Automatic sign-in refresh failed. Reconnect this account in Settings.')
          schedule(60000)
        }
      },
      Math.min(wait, 2147483647),
    )
    refreshTimer.unref?.()
  }
  async function openChat(signal, recovering = false) {
    const selected = await renew(channel(state.active), signal)
    const outgoing = payload(selected, state.protection)
    if (!url) url = await startServer(outgoing)
    await showChat(url, recovering)
    if (!state.launched) await commit({ ...state, launched: true })
    schedule()
    if (!recovering) closeSettings()
  }
  // A lost service invalidates the old port immediately. Let any in-flight
  // credential transaction commit or roll back before starting a replacement.
  function disconnected(message) {
    clearTimeout(refreshTimer)
    url = undefined
    if (message) info(message)
    notify({ kind: 'changed' })
  }
  async function reconnect() {
    while (operation && !closing) await new Promise((resolve) => idle.add(resolve))
    if (closing || locked || !state.active || url) return
    operation = { method: 'recover', controller: new AbortController() }
    try {
      await openChat(operation.controller.signal, true)
      notify({ kind: 'changed' })
    } finally {
      finish()
    }
  }
  async function readyApp() {
    if (!locked && state.active && state.launched) {
      try {
        await openChat(new AbortController().signal)
        return
      } catch (error) {
        notice = publicError(error)
      }
    }
    await showSettings()
  }

  async function change(method, p, signal) {
    switch (method) {
      case 'chatgptUsage':
        await shell.openExternal('https://chatgpt.com/settings/usage?section=token-usage')
        break
      case 'scan':
        detected = readCC()
        break
      case 'renew':
        if (state.active) await renew(channel(state.active), signal)
        schedule()
        break
      case 'start':
        if (p.id && state.active !== p.id) await change('activate', p, signal)
        requireValue(ready(channel(state.active)), 'Select a model before opening chat.')
        await openChat(signal)
        break
      case 'activate': {
        const next = await renew(channel(p.id), signal)
        requireValue(
          ready(next),
          'Complete the model and token limit settings for this channel first.',
        )
        await commit({ ...state, active: next.id }, { apply: true })
        break
      }
      case 'api': {
        requireValue(allowed.includes(p.provider), 'Select an API protocol.')
        const old = p.id ? channel(p.id) : null
        requireValue(
          !old || old.source === 'api',
          'Add an API channel to use a different endpoint.',
        )
        const baseUrl = apiBase(p.baseUrl, p.provider)
        const same = old && baseUrl === old.baseUrl && old.provider === p.provider
        const secret = p.secret || (same ? old.secret : '')
        const c = fresh({
          source: 'api',
          label: p.label,
          provider: p.provider,
          baseUrl,
          secret,
          ...(old ? { id: old.id } : {}),
          ...(same
            ? {
                model: old.model,
                reports: secret === old.secret ? old.reports : [],
                overrides: old.overrides,
              }
            : {}),
        })
        const result = await discover(validate(c), signal)
        if (old && state.active === old.id && url && !ready(result))
          throw new ChannelError(
            'Could not verify the active channel. Add this as a new channel and complete its settings first.',
          )
        await put(result)
        break
      }
      case 'import': {
        const ids = new Set(p.ids)
        const selected = detected.items.filter((c) => ids.has(c.id) && c.action === 'import')
        requireValue(
          ids.size && selected.length === ids.size,
          'Choose the CC Switch channels to import.',
        )
        const channels = [...state.channels]
        for (const item of selected) {
          signal.throwIfAborted()
          const old = channels.find((c) => c.id === item.id)
          const c = fresh({
            ...item,
            ...(old && item.secret === old.secret
              ? {
                  model: old.model,
                  reports: old.reports,
                  overrides: old.overrides,
                }
              : {}),
          })
          const next = await discover(c, signal)
          if (old) channels[channels.indexOf(old)] = next
          else channels.push(next)
        }
        const active = state.active || channels.find(ready)?.id || null
        await commit({ ...state, channels, active }, { apply: ids.has(active) })
        break
      }
      case 'oauth': {
        const old = p.id ? channel(p.id) : null
        requireValue(
          ['chatgpt', 'claude'].includes(p.source) && (!old || old.source === p.source),
          'Select a sign-in method.',
        )
        const isChatGPT = p.source === 'chatgpt'
        if (isChatGPT && !state.hostSaved) await commit({ ...state, hostSaved: true })
        let account
        try {
          account = isChatGPT
            ? await loginChatGPT({
                host: state.host,
                open: (url) => shell.openExternal(url),
                signal,
                previous: old,
              })
            : await claude({ userData, resourcesPath, signal, action: 'login' })
        } catch (error) {
          if (
            isChatGPT &&
            old &&
            error instanceof ChatGPTReconnect &&
            error.issue === 'registration'
          )
            await rememberAccount(old, error.issue)
          throw error
        }
        const previous =
          old ||
          (isChatGPT &&
            state.channels.find((c) => c.source === 'chatgpt' && c.subject === account.subject))
        const label = isChatGPT ? 'ChatGPT' : 'Claude Platform'
        const count = state.channels.filter((c) => c.source === p.source).length
        const c = previous
          ? { ...previous, ...account, reports: [] }
          : fresh({
              ...account,
              source: p.source,
              label: count ? label + ' ' + (count + 1) : label,
            })
        if (isChatGPT && account.issue) {
          await rememberAccount(c, account.issue)
          break
        }
        await put(await discover(c, signal), { rotated: Boolean(previous) })
        break
      }
      case 'refresh':
        await put(await discover(await renew(channel(p.id), signal), signal))
        break
      case 'configure': {
        const c = channel(p.id)
        requireValue(validModel(p.model), 'Enter the model ID supplied by your provider.')
        const manual = c.discovery !== 'listed'
        requireValue(
          manual || c.models.some((m) => m.id === p.model),
          'Select a model from this channel.',
        )
        const next = validate({ ...c, label: p.label, model: p.model })
        if (manual) next.models = await resolve(next, [p.model], signal)
        const detected = next.models.find((m) => m.id === p.model)
        const limits = validateLimits(p)
        const maxOutput = detected.max_output ? null : limits.maxOutput
        const contextWindow = detected.context_window ? null : limits.contextWindow
        const total = contextWindow || detected.context_window
        const output = maxOutput || detected.max_output
        requireValue(
          !(total && output && output > total && (maxOutput || contextWindow)),
          'The output limit cannot exceed the context window. Check both values.',
        )
        next.overrides = (c.overrides ?? []).filter((item) => item.id !== p.model)
        if (maxOutput || contextWindow)
          next.overrides.push({ id: p.model, maxOutput, contextWindow })
        requireValue(
          ready(next),
          'Enter the output token limit documented by this Messages provider.',
        )
        await put(next)
        break
      }
      case 'remove': {
        const c = channel(p.id)
        const disconnect = c.source === 'chatgpt' && !c.issue
        const channels = state.channels.filter((item) => item.id !== c.id)
        const active = state.active === c.id ? channels.find(ready)?.id || null : state.active
        if (url && state.active === c.id) {
          // Removing the active account must not silently move the open
          // conversation or future automatic work to another provider.
          requireValue(!active, 'Switch to the replacement channel first, then remove this one.')
          await host.closeChat?.()
          await stopServer()
          url = undefined
        }
        if (disconnect) await rememberAccount(c, 'signedOut')
        else
          await commit({ ...state, channels, active, launched: Boolean(active && state.launched) })
        try {
          const revocation = AbortSignal.any([signal, AbortSignal.timeout(15000)])
          if (disconnect) await revokePlan(c, revocation)
          if (c.source === 'claude')
            await claude({
              userData,
              resourcesPath,
              signal: revocation,
              action: 'logout',
              account: c,
            })
        } catch {
          info(
            'Removed locally. Revocation was not confirmed. Check connected apps in your provider account.',
          )
        }
        break
      }
      case 'protect':
        requireValue(
          ['failures', 'tested', 'off'].includes(p.protection),
          'Choose an activation rule.',
        )
        await commit({ ...state, protection: p.protection }, { apply: true })
        break
      case 'check': {
        const c = await renew(channel(p.id), signal)
        requireValue(ready(c), 'Choose a model before running a check.')
        requireValue(p.model === c.model, 'The selected model changed. Review it and start again.')
        const report = await evaluate({
          mode: p.mode,
          model: c.model,
          effort: p.effort,
          seed: p.seed || undefined,
          signal,
          query: (prompt, { signal }) =>
            probe(resourcesPath, c, { prompt, effort: p.effort }, signal),
          progress: (progress) => notify({ kind: 'progress', ...progress }),
        })
        signal.throwIfAborted()
        report.date = Date.now()
        await put({ ...c, reports: mergeReports(c.reports, report) })
        break
      }
      default:
        throw new ChannelError('Unknown settings action. Reopen Settings.')
    }
  }
  async function selected({ channel: id, model }) {
    if (closing || locked || state.active !== id) return
    if (operation) {
      pending = { channel: id, model }
      return
    }
    const c = channel(id)
    if (!c.models.some((m) => m.id === model) || c.model === model) return
    operation = { method: 'selected', controller: new AbortController() }
    try {
      await put({ ...c, model }, { apply: false })
      notify({ kind: 'changed' })
    } catch (error) {
      info(publicError(error))
    } finally {
      finish()
    }
  }
  function finish() {
    operation = undefined
    const next = pending
    pending = null
    if (next) void selected(next)
    for (const wake of idle) wake()
    idle.clear()
  }
  async function invoke(method, params = {}) {
    if (method === 'state') return snapshot()
    if (method === 'lookup') {
      const c = channel(params.id)
      requireValue(
        c.discovery !== 'listed' &&
          validModel(params.model) &&
          (!c.secret || !params.model.includes(c.secret)),
        'Enter a valid model ID.',
      )
      const [info] = await resolve(c, [params.model])
      return withLimits(c, info)
    }
    if (method === 'cancel') {
      if (['check', 'oauth', 'import', 'refresh', 'api'].includes(operation?.method))
        operation.controller.abort()
      return
    }
    requireValue(!locked && !closing, locked || 'Kea is closing.')
    requireValue(!operation, 'Wait for the current change to finish, or cancel it first.')
    operation = { method, controller: new AbortController() }
    notice = ''
    try {
      await change(method, params, operation.controller.signal)
    } catch (error) {
      const message = operation.controller.signal.aborted
        ? 'Cancelled. Check saved channels before retrying.'
        : publicError(error)
      throw new ChannelError(message)
    } finally {
      finish()
    }
    return snapshot()
  }
  onModelChange(selected)
  return {
    ready: readyApp,
    disconnected,
    reconnect,
    invoke,
    close() {
      closing = true
      clearTimeout(refreshTimer)
      operation?.controller.abort()
    },
  }
}
