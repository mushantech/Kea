// Translate named bridge methods into profile-scoped operations. The child
// cannot choose a host URL, project root or principal.
'use strict'
function createSessionApi({ api, sidebar, inspect, authorize, current }) {
  const valid = (value, pattern) => typeof value === 'string' && pattern.test(value)
  const operation = /^[a-f0-9]{32}$/
  const invalid = 'Invalid session request. Check the IDs and try again.'
  let navigation
  return async function handle(message, port) {
    if (message.kind === 'navigationReady') {
      const item = navigation
      if (item?.port === port && item.token === message.token) {
        navigation = null
        if (item.same()) item.later()
      }
      return
    }
    const origin = current()
    const { token, method, params: p } = message
    if (!valid(token, operation) || !p || typeof p !== 'object') return
    const same = () => current().port === port && current().session === origin.session
    const respond = (data) => {
      if (same()) port.postMessage({ kind: 'response', token, ...data })
    }
    try {
      const session = p.session ?? origin.session
      if (!valid(session, /^[a-zA-Z0-9_-]{1,80}$/)) throw Error(invalid)
      let value, later
      switch (method) {
        case 'refresh':
          if (!navigator.userActivation.isActive) throw Error('Click Refresh in this chat.')
          value = { requested: true }
          later = () => location.reload()
          break
        case 'openSettings':
          if (!navigator.userActivation.isActive) throw Error('Click Settings in this chat.')
          if (window.keaDesktop) await window.keaDesktop.openSettings()
          value = { desktop: Boolean(window.keaDesktop) }
          break
        case 'openExternal': {
          if (!navigator.userActivation.isActive || typeof p.url !== 'string')
            throw Error('Click a web link in this chat.')
          const url = new URL(p.url)
          if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password)
            throw Error('Use an HTTP or HTTPS URL without credentials.')
          if (window.keaDesktop) await window.keaDesktop.openExternal(url.href)
          else window.open(url.href, '_blank', 'noopener,noreferrer')
          value = { requested: true }
          break
        }
        case 'readFile':
        case 'openFile':
        case 'downloadFile':
        case 'revealFile':
          if (session !== origin.session) throw Error(invalid)
          value = await projectFile(api, origin.session, method, p.path, same)
          break
        case 'models':
          value = (await (await api('models')).json()).models
          break
        case 'chooseFolder': {
          if (!navigator.userActivation.isActive)
            throw Error('Click Open folder to choose a project.')
          const { path } = await (await api('folder', {})).json()
          if (!path || !same()) {
            value = null
            break
          }
          const id = crypto.randomUUID().replaceAll('-', '')
          value = await sidebar.mutate({ kind: 'folder', id, path })
          if (same())
            later = await sidebar.resolve(value.id, p.carry === true && value.id === 'chat-' + id)
          break
        }
        case 'setModel':
        case 'setAccess':
        case 'setWork':
        case 'setEffort': {
          if (!navigator.userActivation.isActive)
            throw Error('Change this setting from the current chat.')
          if (typeof p.value !== 'string' || session !== origin.session) throw Error(invalid)
          if (
            method === 'setAccess' &&
            p.value === 'approve' &&
            origin.access !== 'approve' &&
            !confirm(
              'Enable Approve for me in this chat?\n\nKea checks routine actions locally. Ambiguous actions can use a lighter model on this channel and incur charges. Approved tools run with your local files, network and desktop access. Trust this chat and its interface before enabling.',
            )
          )
            throw Error('Automatic approval was not enabled.')
          if (method === 'setAccess' && p.value === 'full' && origin.access !== 'full') {
            if (
              !confirm(
                'Enable Full access for this chat?\n\nKea can run as you, change local files, access the network directly and control the desktop.',
              )
            )
              throw Error('Full access was not enabled.')
          }
          const action =
            method === 'setModel'
              ? { kind: 'model', id: p.value }
              : method === 'setAccess'
                ? { kind: 'access', access: p.value }
                : method === 'setWork'
                  ? { kind: 'work', work: p.value }
                  : { kind: 'effort', effort: p.value }
          value = await (await api('action/' + origin.session, action)).json()
          break
        }
        case 'list':
          value = await (await api('sessions')).json()
          break
        case 'current':
        case 'original':
        case 'context':
          value = await (await api('read/' + session + '/' + method)).json()
          break
        case 'checkpoint':
          if (!valid(p.at, /^[a-zA-Z0-9_-]{1,96}$/)) throw Error(invalid)
          value = await (await api('context/' + session + '/' + p.at)).json()
          break
        case 'setContext':
          if (
            session !== origin.session ||
            !valid(p.operation, operation) ||
            !Array.isArray(p.items)
          )
            throw Error(invalid)
          value = await (
            await api('context/' + session, {
              operation: p.operation,
              version: p.version,
              items: p.items,
            })
          ).json()
          break
        case 'inspect':
          if (!['working', 'original'].includes(p.view)) throw Error(invalid)
          inspect(p.view)
          value = { id: origin.session }
          break
        case 'open':
          later = await sidebar.resolve(session)
          value = { id: session }
          break
        case 'new':
        case 'fork':
          if (!valid(p.operation, operation)) throw Error(invalid)
          value = await sidebar.mutate(
            method === 'new'
              ? { kind: 'new', id: p.operation, parent: p.parent ?? null }
              : { kind: 'fork', id: p.operation, session, at: p.at },
          )
          break
        case 'rename':
          if (typeof p.title !== 'string') throw Error(invalid)
          value = await sidebar.mutate({ kind: 'rename', id: session, title: p.title })
          break
        case 'restore':
        case 'archive':
          value = await sidebar.mutate({
            kind: 'archive',
            id: session,
            archived: method === 'archive',
          })
          if (method === 'archive' && session === origin.session) later = sidebar.leaveArchived
          break
        case 'retry':
          if (
            session !== origin.session ||
            !valid(p.id, operation) ||
            !valid(p.ticket, operation) ||
            !navigator.userActivation.isActive
          )
            throw Error(invalid)
          value = await (
            await api('action/' + session, { kind: 'retry', id: p.id, ticket: p.ticket })
          ).json()
          break
        case 'resume': {
          if (
            !valid(p.operation, operation) ||
            !valid(p.from, operation) ||
            session !== origin.session ||
            !navigator.userActivation.isActive
          )
            throw Error(invalid)
          authorize()
          value = await (
            await api('action/' + origin.session, {
              kind: 'resume',
              id: p.operation,
              from: p.from,
              access: origin.access,
            })
          ).json()
          break
        }
        case 'edit': {
          if (
            !valid(p.operation, operation) ||
            session !== origin.session ||
            typeof p.at !== 'string' ||
            typeof p.head !== 'string' ||
            typeof p.text !== 'string' ||
            !p.text.trim()
          )
            throw Error(invalid)
          authorize()
          const res = await api('action/' + origin.session, {
            kind: 'revise',
            id: p.operation,
            access: origin.access,
            text: p.text,
            revision: { at: p.at, head: p.head },
          })
          const receipt = await res.json()
          value = { id: p.operation, accepted: receipt.accepted }
          break
        }
        default:
          throw Error(invalid)
      }
      // The reply must reach the initiating page before replacing its frame.
      if (later && same()) navigation = { token, port, later, same }
      respond({ value, navigate: Boolean(later) })
    } catch (error) {
      respond({ error: error.message })
    }
  }
}
