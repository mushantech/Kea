import assert from 'node:assert/strict'
import { getEventListeners } from 'node:events'
import { test } from 'node:test'
import { evaluate } from '../index.mjs'
import { compare, openScorer } from '../fingerprint.mjs'
import { generateTasks } from '../reasoning.mjs'

const settings = { model: 'gpt-5.5', effort: 'high', seed: 'test-1' }
const reasoning = { ...settings, mode: 'reasoning' }
const trace = { ...settings, mode: 'fingerprint' }
const sample = (n, sep = ',') => Array.from({ length: n }, (_, i) => i + 1).join(sep)

test('reject bad settings before any call', async () => {
  let calls = 0
  for (const invalid of [
    { mode: 'other' },
    { model: '' },
    { model: 'gpt-5\nbad' },
    { effort: 'bogus' },
    { seed: 2 ** 32 },
    { seed: -1 },
    { seed: ' ' },
    { query: null },
    { progress: false },
  ]) {
    await assert.rejects(
      evaluate({
        ...reasoning,
        query: () => {
          calls++
        },
        ...invalid,
      }),
      TypeError,
    )
  }
  assert.equal(calls, 0)
})

test('reasoning scores once per task, pins model and effort, emits only safe case summaries', async () => {
  const tasks = generateTasks(reasoning.seed)
  for (const [correct, score, status] of [
    [6, 100, 'pass'],
    [5, 83, 'pass'],
    [4, 67, 'review'],
    [0, 0, 'review'],
  ]) {
    const prompts = []
    const progress = []
    const controller = new AbortController()
    const signal = controller.signal
    let busy = false
    const result = await evaluate({
      ...reasoning,
      signal,
      progress: (e) => progress.push(e),
      query: async (prompt, options) => {
        assert.deepEqual(options, { signal })
        assert.equal(busy, false)
        busy = true
        const i = prompts.length
        prompts.push(prompt)
        await Promise.resolve()
        busy = false
        return i < correct ? String(tasks[i].answer) : 'private-response-marker'
      },
    })
    assert.deepEqual(
      prompts,
      tasks.map((t) => t.prompt),
    )
    assert.deepEqual(
      progress,
      Array.from({ length: 7 }, (_, completed) => ({ mode: 'reasoning', completed, total: 6 })),
    )
    assert.deepEqual(result, {
      ...reasoning,
      version: 1,
      suite: 'kea-reasoning-v1',
      status,
      reason: status === 'pass' ? null : 'below_threshold',
      score,
      correct,
      total: 6,
      completed: 6,
      failed: 0,
      skipped: 0,
      cases: tasks.map(({ id, label }, i) => ({
        id,
        label,
        status: i < correct ? 'pass' : 'miss',
      })),
    })
    assert.deepEqual(JSON.parse(JSON.stringify(result)), result)
    assert.equal(getEventListeners(signal, 'abort').length, 0)
  }
})

test('a partial or empty run never becomes a pass or a zero score', async () => {
  for (const mode of ['reasoning', 'fingerprint']) {
    const tasks = generateTasks(settings.seed)
    for (const successful of [0, 2]) {
      let calls = 0
      const result = await evaluate({
        ...settings,
        mode,
        query: async () => {
          const i = calls++
          if (i < successful)
            return mode === 'reasoning' ? String(tasks[i].answer) : sample(321 + i)
          if (!successful) return ' \n'
          throw new Error('private-transport-marker')
        },
      })
      assert.equal(calls, successful + 1)
      assert.equal(result.completed, calls)
      assert.equal(result.failed, 1)
      assert.equal(result.skipped, result.total - calls)
      assert.equal(result.status, successful ? 'inconclusive' : 'failed')
      assert.equal(result.reason, 'request_failed')
      assert.doesNotMatch(JSON.stringify(result), /private-transport-marker/)
      if (mode === 'reasoning') {
        assert.equal(result.score, null)
        assert.equal(result.correct, successful)
        assert.deepEqual(
          result.cases.map((x) => x.status),
          tasks.map((_, i) => (i < successful ? 'pass' : i === successful ? 'failed' : 'skipped')),
        )
      } else {
        assert.equal(result.valid, successful)
        assert.equal(result.detected, null)
        assert.equal(result.confidence, null)
      }
    }
  }
})

test(
  'pre-cancel, cancel during an unresponsive request or between requests stops further calls',
  { timeout: 3000 },
  async () => {
    for (const options of [reasoning, trace]) {
      for (const when of ['before', 'during', 'between']) {
        let calls = 0
        const controller = new AbortController()
        const cancel = () => controller.abort('private-cancel-marker')
        if (when === 'before') cancel()
        await assert.rejects(
          evaluate({
            ...options,
            signal: controller.signal,
            progress: ({ completed }) => {
              if (when === 'between' && completed === 1) cancel()
            },
            query: async () => {
              calls++
              if (when === 'during') {
                queueMicrotask(cancel)
                return new Promise(() => {})
              }
              return '1'
            },
          }),
          (error) =>
            error.name === 'AbortError' && !error.message.includes('private-cancel-marker'),
        )
        assert.equal(calls, when === 'before' ? 0 : 1)
        assert.equal(getEventListeners(controller.signal, 'abort').length, 0)
      }
    }
  },
)

test('ModelTrace rejects malformed, truncated, oversized and duplicate samples', async () => {
  for (const [values, valid] of [
    [['refused', 'response-marker', 'x'], 0],
    [[sample(110), sample(320), sample(321)], 2],
    [[sample(320), sample(320, ' '), sample(320, ', ')], 1],
    [['1 '.repeat(1000), '1 '.repeat(9000), '356,'.repeat(320)], 0],
  ]) {
    const out = await evaluate({ ...trace, query: async () => values.shift() })
    assert.equal(out.valid, valid)
    assert.equal(out.status, 'inconclusive')
    assert.equal(out.reason, 'invalid_sample')
    assert.equal(out.completed, 3)
    assert.equal(out.failed, 0)
    assert.equal(out.detected, null)
    assert.equal(out.candidate, null)
    assert.doesNotMatch(JSON.stringify(out), /response-marker|1,2,3/)
  }
})

test('real ModelTrace scorer runs offline and declines three artificial counting sequences', async () => {
  const prompts = []
  const out = await evaluate({
    ...trace,
    query: async (prompt) => sample(320 + prompts.push(prompt)),
  })
  assert.equal(new Set(prompts).size, 3)
  assert.equal(out.completed, 3)
  assert.equal(out.valid, 3)
  assert.equal(out.status, 'inconclusive')
  assert.equal(out.reason, 'outside_library_or_incompatible')
  assert.equal(out.match, 'unknown')
  assert.equal(out.detected, null)
  assert.ok(out.unknown > 0.95)
  assert.ok(typeof out.candidate === 'string' && out.confidence < 0.05)
  assert.deepEqual(JSON.parse(JSON.stringify(out)), out)
  assert.doesNotMatch(JSON.stringify(out), /1,2,3/)
})

test('keep near ties, insufficient absolute confidence and open-set rejection distinct', async () => {
  const { core, bank } = await openScorer()
  assert.equal(bank.models.length, 23)
  for (const [known, unknown, reason] of [
    [[0.5, 0.41], 0.09, 'insufficient_margin_over_rival'],
    [[0.4, 0.21, 0.2], 0.19, 'below_absolute_probability_floor'],
    [[0.49, 0.05], 0.46, 'outside_library_or_incompatible'],
    [[0.6, 0.25], 0.15, null],
  ]) {
    const decision = core.evaluateSelectiveDecision(
      known,
      unknown,
      ['a', 'b', 'c'].slice(0, known.length),
    )
    assert.equal(decision.reject_reason, reason)
    assert.equal(decision.predicted_source, reason ? null : 'a')
  }
})

test('only an exact model ID match can pass attribution', () => {
  assert.equal(compare('openai/GPT-5.5', 'gpt-5.5'), 'exact')
  assert.equal(compare('anthropic/claude-opus-4-8', 'claude-opus-4-8'), 'exact')
  assert.equal(compare('gpt-5.5-20260101', 'gpt-5.5'), 'family')
  assert.equal(compare('claude-opus-4-8', 'gpt-5.5'), 'different')
  assert.equal(compare('private-alias', 'gpt-5.5'), 'unknown')
  assert.equal(compare('gpt-5.5', null), 'unknown')
})
