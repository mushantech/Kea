// Main-process only. The host pins a channel and issues isolated, no-tool
// requests. No prompt, answer, exception text or service URL enters a report.
import { randomInt } from 'node:crypto'
import * as trace from './fingerprint.mjs'
import * as reasoning from './reasoning.mjs'

function checkCancelled(signal) {
  if (signal?.aborted) throw new DOMException('Model check cancelled.', 'AbortError')
}

async function ask(query, prompt, signal) {
  checkCancelled(signal)
  let onCancel
  const cancelled = new Promise((resolve) => {
    onCancel = () => resolve(null)
    signal?.addEventListener('abort', onCancel, { once: true })
  })
  try {
    const text = await Promise.race([query(prompt, { signal }), cancelled])
    return typeof text === 'string' && text.trim() ? text : null
  } catch {
    return null
  } finally {
    signal?.removeEventListener('abort', onCancel)
    checkCancelled(signal)
  }
}

export async function evaluate({
  mode,
  model,
  effort = 'auto',
  seed = randomInt(2 ** 32),
  query,
  signal,
  progress = () => {},
}) {
  if (
    !['fingerprint', 'reasoning'].includes(mode) ||
    typeof model !== 'string' ||
    !/^[!-~]{1,256}$/.test(model) ||
    !['auto', 'low', 'medium', 'high', 'xhigh', 'max'].includes(effort) ||
    !(
      (typeof seed === 'string' && /^[A-Za-z0-9_.:-]{1,64}$/.test(seed)) ||
      (Number.isInteger(seed) && seed >= 0 && seed < 2 ** 32)
    ) ||
    typeof query !== 'function' ||
    typeof progress !== 'function'
  )
    throw new TypeError('Invalid model check settings.')

  checkCancelled(signal)
  const fingerprint = mode === 'fingerprint'
  const tasks = fingerprint ? trace.challenges(seed) : reasoning.generateTasks(seed)
  const total = tasks.length
  const result = {
    version: 1,
    mode,
    model,
    effort,
    seed,
    suite: fingerprint ? trace.suite : reasoning.suite,
    status: 'failed',
    reason: null,
    total,
    completed: 0,
    failed: 0,
    skipped: total,
    ...(fingerprint
      ? {
          detected: null,
          candidate: null,
          confidence: null,
          unknown: null,
          match: 'unknown',
          valid: 0,
        }
      : {
          score: null,
          correct: 0,
          cases: tasks.map(({ id, label }) => ({ id, label, status: 'skipped' })),
        }),
  }
  const update = () => progress({ mode, completed: result.completed, total })
  update()
  let scorer
  if (fingerprint) {
    try {
      scorer = await trace.openScorer()
    } catch {
      checkCancelled(signal)
      return { ...result, reason: 'scorer_unavailable' }
    }
  }
  const answers = []
  for (const [i, task] of tasks.entries()) {
    const answer = await ask(query, task.prompt, signal)
    result.completed++
    result.skipped--
    if (!answer) {
      result.failed++
      result.reason = 'request_failed'
      if (!fingerprint) result.cases[i].status = 'failed'
    } else if (fingerprint) {
      answers.push(answer)
    } else {
      const correct = reasoning.grade(answer, task.answer)
      result.cases[i].status = correct ? 'pass' : 'miss'
      if (correct) result.correct++
    }
    update()
    checkCancelled(signal)
    if (!answer) break
  }
  if (fingerprint) {
    try {
      const scored = trace.fingerprint(scorer, model, tasks, answers)
      if (!result.failed) return { ...result, ...scored }
      result.valid = scored.valid
    } catch {
      return { ...result, reason: 'scorer_unavailable' }
    }
  }
  if (result.failed) {
    result.status = result.completed === 1 ? 'failed' : 'inconclusive'
    return result
  }
  result.score = Math.round((100 * result.correct) / total)
  result.status = result.correct >= 5 ? 'pass' : 'review'
  if (result.status === 'review') result.reason = 'below_threshold'
  return result
}
