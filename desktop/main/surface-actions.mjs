import { createHash } from 'node:crypto'

// This function is serialized into a separate isolated world. Never evaluate
// a page or model supplied program. Tokens identify actual live DOM nodes.
function inspect(request) {
  const store = (globalThis.keaControls ??= {
    epoch: crypto.getRandomValues(new Uint32Array(2)).join('-'),
    ids: new WeakMap(),
    next: 0,
  })
  function identifier(item) {
    if (!store.ids.has(item)) store.ids.set(item, 'w' + store.epoch + '-' + ++store.next)
    return store.ids.get(item)
  }
  const clean = (text, max = 140) =>
    String(text ?? '')
      .replace(/\s+/g, ' ')
      .trim()
      .slice(0, max)
  const controls = []
  const nodesById = new Map()
  const selector = [
    'a[href]',
    'button',
    'input',
    'select',
    'textarea',
    'summary',
    '[contenteditable=true]',
    '[role=button]',
    '[role=link]',
    '[role=checkbox]',
    '[role=radio]',
    '[role=tab]',
    '[role=textbox]',
    '[role=option]',
    '[role=switch]',
    '[role=combobox]',
    '[role=menuitem]',
  ].join(',')
  const editable = (item) =>
    item &&
    !['password', 'file', 'hidden'].includes(item.type) &&
    (item.isContentEditable ||
      item.matches(
        'textarea,input:not([type]),input:is([type=text],[type=email],[type=search],[type=number],[type=tel],[type=url])',
      ))
  const focused = () => {
    let item = document.activeElement
    while (item?.shadowRoot?.activeElement) item = item.shadowRoot.activeElement
    return item
  }
  function hitAt(x, y) {
    let hit = document.elementFromPoint(x, y)
    for (let depth = 0; depth < 32 && hit?.shadowRoot; depth++) {
      const nested = hit.shadowRoot.elementFromPoint(x, y)
      if (nested === hit || !nested) break
      hit = nested
    }
    return hit
  }
  function describe(item) {
    const field = item.isContentEditable || item.matches('select,textarea,input')
    const label =
      item.getAttribute('aria-label') ||
      item.labels?.[0]?.innerText ||
      item.placeholder ||
      (field ? '' : item.innerText) ||
      item.title
    const role =
      item.getAttribute('role') || (item.tagName === 'INPUT' ? item.type : item.localName)
    return { role: clean(role, 48), label: clean(label) }
  }
  if (request.action === 'checkInput') {
    const item = focused()
    return { allowed: !item || !['password', 'file'].includes(item.type) }
  }
  // Include open web components without traversing arbitrary frame origins.
  const roots = [document]
  let budget = 5000
  for (const root of roots) {
    const nodes = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT)
    while (budget-- > 0 && roots.length < 64 && nodes.nextNode()) {
      if (nodes.currentNode.shadowRoot) roots.push(nodes.currentNode.shadowRoot)
    }
  }
  for (const root of roots)
    for (const item of root.querySelectorAll(selector)) {
      if (controls.length >= 96) break
      if (['password', 'file', 'hidden'].includes(item.type)) continue
      const rect = item.getBoundingClientRect()
      const left = Math.max(0, rect.left),
        top = Math.max(0, rect.top)
      const right = Math.min(innerWidth, rect.right),
        bottom = Math.min(innerHeight, rect.bottom)
      if (left >= right || top >= bottom) continue
      const x = Math.floor((left + right) / 2),
        y = Math.floor((top + bottom) / 2)
      const hit = hitAt(x, y)
      if (!hit || !item.contains(hit)) continue
      const element = identifier(item)
      const disabled = item.matches(':disabled,[aria-disabled=true]')
      const dropdown = item.localName === 'select' && !item.multiple
      const options = dropdown
        ? [...item.options].filter(
            (option) => !option.matches(':disabled,[hidden]') && !option.parentElement?.hidden,
          )
        : []
      if (request.element === element) {
        if (disabled) return { error: 'The requested control is disabled.' }
        if (request.action === 'fill') {
          if (dropdown) {
            const matches = options.filter((option) => clean(option.label) === request.value)
            if (matches.length !== 1)
              return { error: 'Choose a unique, enabled option by its exact label.' }
            if (!matches[0].selected) {
              item.selectedIndex = matches[0].index
              item.dispatchEvent(new Event('input', { bubbles: true, composed: true }))
              item.dispatchEvent(new Event('change', { bubbles: true }))
            }
            return { selected: true }
          }
          if (!editable(item) || item.readOnly) return { error: 'Choose an editable text field.' }
          item.focus({ preventScroll: true })
          if (focused() !== item) return { error: 'The requested field lost focus.' }
          if (item.isContentEditable) {
            const range = document.createRange()
            range.selectNodeContents(item)
            const selection = getSelection()
            selection.removeAllRanges()
            selection.addRange(range)
          } else item.select()
        }
        return { x, y }
      }
      const row = { element, ...describe(item), x, y }
      if (disabled) row.disabled = true
      if (focused() === item) row.focused = true
      if (dropdown) {
        row.options = options.slice(0, 32).map((option) => clean(option.label))
        row.selected = clean(item.selectedOptions[0]?.label)
      }
      if (['checkbox', 'radio'].includes(item.type)) row.checked = item.checked
      if (request.action === 'reviewTargets') nodesById.set(element, item)
      controls.push(row)
    }
  if (request.element) return { error: 'The control changed. Observe the window again.' }
  if (request.action === 'reviewTargets') {
    const ids = []
    // Keep navigation details in the local comparison, away from the reviewer.
    const binding = (item) => [
      identifier(item),
      item.closest('a')?.href,
      item.form?.action,
      item.formAction,
    ]
    const named = (item) => {
      if (!item || ['password', 'file', 'hidden'].includes(item.type))
        throw new Error('The target is unavailable.')
      ids.push(binding(item))
      if (item.matches(selector)) return describe(item)
      // A canvas or unlabeled region has no reliable caption. Never infer a
      // label from an arbitrary container's body or from an editable value.
      return { role: clean(item.localName, 32), label: clean(item.getAttribute('aria-label')) }
    }
    const at = (x, y) => {
      const item = hitAt(x, y)
      const label = item?.closest('label')
      return named(item?.closest(selector) || label?.control || item)
    }
    const targets = request.targets.map((step, index) => {
      if (step.element) {
        const row = controls.find((c) => c.element === step.element)
        if (!row || row.disabled) throw new Error('The control is stale.')
        ids.push(binding(nodesById.get(row.element)))
        return { role: row.role, label: row.label }
      }
      if (step.action === 'drag') return { from: at(step.x, step.y), to: at(step.endX, step.endY) }
      if (step.x !== undefined) return at(step.x, step.y)
      // Subsequent keyboard actions can depend on a previous click or Tab.
      if (!index && ['type', 'key'].includes(step.action)) return named(focused())
      return null
    })
    return { origin: location.origin, targets, epoch: store.epoch, route: location.href, ids }
  }
  // Limit the summary to visible text nodes. Avoid collecting passwords,
  // off-screen sections and content-editable text from the DOM.
  const lines = []
  let length = 0
  let remaining = 900
  for (const root of roots) {
    const tree = document.createTreeWalker(root.body || root, NodeFilter.SHOW_TEXT)
    while (remaining-- > 0 && length < 3500 && tree.nextNode()) {
      const node = tree.currentNode
      const item = node.parentElement
      if (
        !item ||
        item.isContentEditable ||
        item.closest('textarea,select,script,style,noscript,[hidden],[aria-hidden=true]')
      )
        continue
      const text = clean(node.nodeValue, 320)
      if (!text || !item.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) continue
      const rect = item.getBoundingClientRect()
      if (rect.top < innerHeight && rect.bottom > 0 && rect.left < innerWidth && rect.right > 0) {
        lines.push(text)
        length += text.length
      }
    }
  }
  return {
    title: clean(document.title, 180),
    width: innerWidth,
    height: innerHeight,
    scrollY: Math.round(scrollY),
    controls,
    text: lines.join(' ').slice(0, 3500),
  }
}

const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
const inspectSource = '(' + inspect.toString() + ')'
async function examine(contents, request = {}) {
  const payload = JSON.stringify({
    action: request.action,
    element: request.element,
    targets: request.targets,
    value: request.action === 'fill' ? request.value : undefined,
  })
  return contents.executeJavaScriptInIsolatedWorld(1003, [
    { code: inspectSource + '(' + payload + ')' },
  ])
}

function keyState(value) {
  const parts = value.toLowerCase().split('+')
  const key = parts.pop()
  const modifiers = parts.reduce(
    (flags, part) =>
      flags |
      ({
        cmd: 4,
        command: 4,
        meta: 4,
        win: 4,
        ctrl: 2,
        control: 2,
        alt: 1,
        option: 1,
        shift: 8,
      }[part] || 0),
    0,
  )
  const named = {
    space: [' ', 32, 'Space'],
    tab: ['Tab', 9],
    return: ['Enter', 13],
    enter: ['Enter', 13],
    escape: ['Escape', 27],
    esc: ['Escape', 27],
    backspace: ['Backspace', 8],
    delete: ['Delete', 46],
    left: ['ArrowLeft', 37],
    up: ['ArrowUp', 38],
    right: ['ArrowRight', 39],
    down: ['ArrowDown', 40],
    end: ['End', 35],
    home: ['Home', 36],
    pageup: ['PageUp', 33],
    pagedown: ['PageDown', 34],
  }
  const [name, windowsVirtualKeyCode, code = name] = named[key] || [
    modifiers & 8 ? key.toUpperCase() : key,
    key.toUpperCase().charCodeAt(0),
    (/^[0-9]$/.test(key) ? 'Digit' : 'Key') + key.toUpperCase(),
  ]
  return { key: name, code, windowsVirtualKeyCode, modifiers }
}

// This read-only operation is available on the private host pipe only.
// Recompute the stamp just before dispatch. A page change during a remote
// review must not redirect input to a new document or a replacement button.
async function reviewTargets(contents, steps) {
  const targets = steps.map(({ action, x, y, endX, endY, element }) => ({
    action,
    x,
    y,
    endX,
    endY,
    element,
  }))
  const view = await examine(contents, { action: 'reviewTargets', targets })
  const stamp = createHash('sha256')
    .update(JSON.stringify([targets, view]))
    .digest('hex')
  return { origin: view.origin, targets: view.targets, stamp }
}

export async function operate(contents, plan, size) {
  const send = (name, fields) => contents.debugger.sendCommand(name, fields)
  const mouse = (type, x, y, fields = {}) =>
    send('Input.dispatchMouseEvent', { type, x, y, ...fields })
  const key = async (value) => {
    const fields = keyState(value)
    const plain = (fields.modifiers & 7) === 0
    const text = !plain
      ? ''
      : fields.key === 'Enter'
        ? '\r'
        : fields.key.length === 1
          ? fields.key
          : ''
    const commands = fields.modifiers & 6 && fields.key === 'a' ? ['selectAll'] : []
    await send('Input.dispatchKeyEvent', {
      type: text ? 'keyDown' : 'rawKeyDown',
      ...fields,
      text,
      commands,
    })
    await send('Input.dispatchKeyEvent', { type: 'keyUp', ...fields })
  }
  const observe = ['browse', 'observe', 'screenshot'].includes(plan.action)
  const steps = observe ? [] : (plan.steps ?? [plan])
  let completed = 0
  const fail = (error) => ({ error, completed, window: 'web' })
  const onScreen = (x, y) =>
    Number.isInteger(x) &&
    x >= 0 &&
    x < size.width &&
    Number.isInteger(y) &&
    y >= 0 &&
    y < size.height
  for (const step of steps) {
    if (
      (step.x !== undefined && !onScreen(step.x, step.y)) ||
      (step.action === 'drag' && !onScreen(step.endX, step.endY))
    )
      return fail('Coordinates outside the background window. Observe its size first.')
  }
  try {
    const startPage = contents.getURL()
    const documentId = contents.mainFrame.routingId
    if (plan.action === 'reviewTargets') return await reviewTargets(contents, plan.targets)
    if (plan.reviewStamp && (await reviewTargets(contents, steps)).stamp !== plan.reviewStamp)
      return fail('The target changed during review. Observe the page again before sending input.')
    for (const step of steps) {
      if (
        step.action !== 'wait' &&
        (contents.isLoadingMainFrame() ||
          contents.getURL() !== startPage ||
          contents.mainFrame.routingId !== documentId)
      )
        return fail('The page navigated. Observe the new view before continuing.')
      let { x, y } = step
      if (step.element) {
        const ref = await examine(contents, step)
        if (ref.error) return fail(ref.error)
        if (ref.selected) {
          completed++
          continue
        }
        x = ref.x
        y = ref.y
      }
      switch (step.action) {
        case 'wait':
          await delay(step.ms)
          break
        case 'type':
        case 'fill':
          if (!(await examine(contents, { action: 'checkInput' })).allowed)
            return fail('The current field requires direct user input.')
          if (step.value === '' && step.action === 'fill') await key('backspace')
          else await send('Input.insertText', { text: step.value })
          break
        case 'key':
          await key(step.value)
          break
        case 'move':
          await mouse('mouseMoved', x, y)
          break
        case 'scroll':
          await mouse('mouseWheel', x ?? size.width / 2, y ?? size.height / 2, {
            deltaX: 0,
            deltaY: -step.lines * 40,
          })
          await delay(65)
          break
        case 'drag':
          await mouse('mouseMoved', x, y)
          await mouse('mousePressed', x, y, { button: 'left', buttons: 1, clickCount: 1 })
          for (let n = 1; n <= 8; n++) {
            await mouse(
              'mouseMoved',
              x + ((step.endX - x) * n) / 8,
              y + ((step.endY - y) * n) / 8,
              { button: 'left', buttons: 1 },
            )
          }
          await mouse('mouseReleased', step.endX, step.endY, { button: 'left', clickCount: 1 })
          break
        case 'press':
        case 'click':
        case 'double_click':
        case 'right_click': {
          const right = step.action === 'right_click'
          const button = right ? 'right' : 'left'
          await mouse('mouseMoved', x, y)
          for (let n = 1; n <= (step.action === 'double_click' ? 2 : 1); n++) {
            await mouse('mousePressed', x, y, { button, buttons: right ? 2 : 1, clickCount: n })
            await mouse('mouseReleased', x, y, { button, clickCount: n })
          }
          break
        }
        default:
          return fail('Unsupported background window operation.')
      }
      completed++
    }
    if (steps.length) await delay(38)
    const result = { window: 'web', completed, ...(await examine(contents)) }
    if (plan.capture || plan.action === 'screenshot') {
      const image = await send('Page.captureScreenshot', {
        format: 'jpeg',
        quality: 77,
        fromSurface: true,
        captureBeyondViewport: false,
      })
      if (!image.data || image.data.length > 6_000_000)
        return fail('Could not capture this window.')
      result.jpeg = image.data
    }
    return result
  } catch {
    return fail('The view changed or closed. Observe before repeating any action.')
  }
}
