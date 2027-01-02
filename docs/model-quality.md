# Model checks

English · [简体中文](model-quality.zh-CN.md) · [Desktop](desktop.md)

Use **Settings → Model checks** to compare a channel with a known reference or repeat a reasoning test at another effort. Each run fixes the channel, model, effort and seed. The two checks measure different properties.

| Check | Requests per run | What the result means |
| --- | --- | --- |
| Fingerprint | Up to 3 | Whether three samples are consistent with one entry in a statistical reference library |
| Reasoning | Up to 6 | How many independently generated, locally scored integer problems the model answered correctly |

Requests use only English test prompts. They carry no conversation history, project files or tool definitions. Scoring runs locally. A check may consume provider credits. A failed request or blank answer ends the check. Kea does not retry it. Cancellation stops later requests and leaves no new report.

## Interpret a result

Use the same public seed, suite version and effort when comparing channels. A seed reproduces the questions. Answers can vary. Repeat with a different seed before making an important routing decision.

- For an unexpected fingerprint, check the channel's model ID, dated aliases, system prompt and routing. Similar models can overlap. A mismatch warrants investigation. The test cannot authenticate the server or prove a model substitution.
- Reasoning is a six-item sample. One miss changes the result by about 17 percentage points. Check answer formatting, truncation and supported effort levels. Use unseen project tests to evaluate the work you actually care about.
- **Learning** uses reports for the same channel, model and effort. The default pauses new policy activations on a completed low reasoning score or an accepted fingerprint mismatch. The strict option requires a recent reasoning pass. An interrupted retest cannot reinstate an old pass or remove a previous risk. The guard is rechecked at adoption time. Normal chat, tools and previously activated policies remain available.

## Fingerprint method

Kea pins [ModelTrace revision 9dfc8ae9e6a1](https://github.com/xqy2006/ModelTrace/tree/9dfc8ae9e6a162b5a7f27e088bf7db7e2ecca6ab). The [scoring core](https://github.com/xqy2006/ModelTrace/blob/9dfc8ae9e6a162b5a7f27e088bf7db7e2ecca6ab/static/fingerprint-core.js) and unified reference library contain 23 GPT and Claude profiles. The build verifies the original bytes, changes the scorer's extension to `.mjs` and ships the upstream [MIT license](../desktop/quality/ModelTrace-LICENSE.txt).

The [upstream challenge](https://github.com/xqy2006/ModelTrace/blob/9dfc8ae9e6a162b5a7f27e088bf7db7e2ecca6ab/static/challenge-browser.js) is adapted to English. Three prompts request different lengths of 308–342 integers in the range 1–355. Language, system instructions, routing and generation settings can change preferences. **The English challenge has no independent accuracy calibration on live channels.**

Each response must yield at least 55% of the target length, rounded up, with a minimum of 80. Kea rejects duplicates, sequences longer than twice the target and raw answers over 16,384 UTF-16 units. All three samples must be valid. The top candidate needs an estimated probability of at least 0.46, at least 1.65 times the runner-up and at least 1.40 times the unknown-source estimate. Otherwise the scorer abstains.

## Reasoning method

`kea-reasoning-v1` uses the idea of seeded generation and local verification from [Reasoning Gym](https://github.com/open-thought/reasoning-gym). The six generators and graders are implemented in Kea. Each prompt requests one nonnegative decimal integer. Whitespace and leading zeroes are allowed. Additional prose, competing candidates and decimals fail the format check. Kea does not request or store private chain-of-thought.

The tasks cover precedence-constrained permutations, a least-cost route with a free leg, grid paths with one diagonal, sequential state transfers, budgeted choices with exclusions and identifying a single false count. Five or six correct answers pass. A completed run with fewer correct answers warrants review.

## Integration

See the [module entry point](../desktop/quality/index.mjs). A caller supplies `query(prompt, { signal })` for a tool-free text response and handles timeouts, cancellation and incomplete responses. The caller associates reports with the channel and timestamp. Keep secrets out of model IDs and seeds.

- `mode` is `reasoning` or `fingerprint`. The default effort is `auto`. Supply a 32-bit unsigned integer seed, or 1–64 letters, digits, periods, underscores, colons or hyphens. Omitting it generates a random seed.
- `progress({mode, completed, total})` runs initially and after each attempt. Cancellation raises `AbortError`. Reports use schema version 1 and contain `model, effort, seed, suite, status, reason, total, completed, failed, skipped`. They omit raw prompts, answers, API addresses and provider errors.
- Reasoning adds `correct, score, cases`. The score is the rounded percentage, or null for an incomplete run. Item statuses are `pass`, `miss`, `failed` and `skipped`.
- Fingerprinting adds `valid, candidate, confidence, unknown, detected, match`. Probabilities range from 0 to 1. Only a non-null `detected` means the classifier accepted a candidate. `match` can be `exact`, `family`, `different` or `unknown`.

| Result | Next step |
| --- | --- |
| `pass` | Interpret the specific check. A matching fingerprint cannot substitute for a reasoning pass |
| `review` | Inspect `below_threshold` or `model_difference`, then retest under comparable conditions |
| `inconclusive` | Check for truncation, refusals, duplicated samples, unsupported aliases or a weak candidate lead |
| `request_failed` | Review the connection, credentials and quota. A failure on the first request is `failed`. A later failure is `inconclusive` |
| `scorer_unavailable` | Rebuild assets or repair the app. Invalid resources stop the check before a model request |

## Build and verify

Use Node.js 24 or later in the repository root. The first preparation downloads three pinned assets, checking lengths and SHA-256 digests. Later builds reuse verified local files. The installed app carries its own scorer.

```sh
node desktop/quality/prepare.mjs
node desktop/quality/prepare.mjs --check
node --test desktop/quality/tests/*.test.mjs
```

An offline build can point `KEA_MODELTRACE_DIR` to a checkout of the pinned upstream revision. Preserve upstream line endings. The ordinary tests independently verify 600 generated questions over 100 seeds and cover cancellation, truncation, thresholds and recovery. To replay the pinned upstream references, run

```sh
export KEA_MODELTRACE_DIR=/path/to/ModelTrace
node desktop/quality/prepare.mjs
node desktop/quality/tests/reference.mjs
```

The replay covers the 23 known profiles and four kinds of model claims. It demonstrates compatibility on reference samples. These offline tests make no live model calls. Raw replay sequences are excluded from installers.

Update the [asset lock](../desktop/quality/assets.mjs), suite version, reference replay summary and assertions together. For rollback, restore code and assets from the same revision, prepare the resources and rebuild. Older reports retain their suite labels.
