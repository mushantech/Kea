# Kea 桌面版模型检测

[English](model-quality.md) · 简体中文

为同一个渠道、模型 ID 和思考强度分别运行两项检测。模型指纹反映回答的统计特征，推理检测反映这组题的实际表现。两者都可能随渠道路由、采样设置、思考强度和提示词变化。没有任何一项能保证模型身份、通用智力或一次 RSI 更新的质量。

| 检测 | 本次最多调用模型 | 结果解读 |
| --- | ---: | --- |
| Fingerprint | 3 次 | 将三组独立的数字序列与 ModelTrace 参考库比较，证据不足时保留未知。 |
| Reasoning | 6 次 | 每题单独请求，按本地计算的答案判分。答对 5 或 6 道通过，其余完整结果提示复核。 |

每次请求只提供英文测试题，不需要聊天记录、项目数据或工具。测试调用可能消耗渠道额度。评分器在本机运行，不会把结果交给另一个模型或第三方识别服务。若请求失败或返回空白，当前检测停止，不会自动重试。取消会终止后续调用，已经发出的请求可能计费。

## 如何使用结果

- 比较两个渠道时，使用相同的题组版本、公开种子和思考强度。相同种子复现题目，模型回答仍可能变化。再换一组种子复测，可以观察表现是否稳定。
- 指纹接近另一个型号时，先核对渠道别名、日期后缀、系统提示和路由策略。未知结果不能证明渠道换了模型。库外模型也可以单独跑推理检测。
- 推理分数只覆盖六种短题。一次失误相当于约 17 个百分点。低分时检查模型能否按要求只返回整数，以及所选思考强度和输出上限是否合适。对重要任务，还应使用与项目相关的留出测试。
- RSI 使用当前渠道、模型和思考强度的报告。只有完整推理检测能给出通过或低分结论，指纹匹配无法替代它。中断和失败的评测没有推理分数。检测模块本身不会切换模型、修改工作区或发布 Harness。

## 检测细节

### ModelTrace 指纹

Kea 锁定 [ModelTrace 的提交 9dfc8ae9e6a1](https://github.com/xqy2006/ModelTrace/tree/9dfc8ae9e6a162b5a7f27e088bf7db7e2ecca6ab)。[评分核心](https://github.com/xqy2006/ModelTrace/blob/9dfc8ae9e6a162b5a7f27e088bf7db7e2ecca6ab/static/fingerprint-core.js)和统一参考库按上游原始字节打包，覆盖 GPT、Claude 两个系列的 23 个参考档案。`fingerprint-core.js` 仅将扩展名改成 `.mjs`。上游采用 MIT 许可，[许可原文](../desktop/quality/ModelTrace-LICENSE.txt)随源码保留，构建时校验并打包上游 LICENSE。

Kea 将[上游中文挑战](https://github.com/xqy2006/ModelTrace/blob/9dfc8ae9e6a162b5a7f27e088bf7db7e2ecca6ab/static/challenge-browser.js)改写为英文，三次请求分别要求提供 308 到 342 个整数，目标长度各不相同，数值范围为 1 到 355。语言、系统提示和模型接入方式均可能改变数字偏好。上游说明其 GPT 参考样本来自 Codex，Claude 参考样本来自 OAIPro。邻近版本的输出分布可能重叠。**英文挑战在真实渠道上的识别率尚未独立校准**。

每份回答需通过上游解析器，至少保留目标长度的 55%，向上取整且至少为 80。Kea 排除超过目标长度两倍、原始回答超过 16,384 个 UTF-16 单元或与先前解析序列相同的样本。三份都有效才运行归因。使用上游默认阈值，第一候选的估计概率需至少为 0.46，同时至少达到第二候选的 1.65 倍及未知来源的 1.40 倍。未达阈值会拒判。

### 推理题组

`kea-reasoning-v1` 借鉴 [Reasoning Gym](https://github.com/open-thought/reasoning-gym) 按种子生成问题和自动验算的思路。题目模板、生成器和判分实现由 Kea 独立编写，未引入其题库或运行依赖。

六道题依次要求计数满足先后条件的排列、计算一次免单后的最低路费、统计带一次对角移动的避障路径、追踪分轮转移的状态、在预算及互斥条件下优化组合、从一组计数报告中定位唯一错误。每道题要求单个十进制非负整数。外层空白和前导零可接受，额外文字、多个候选或小数会记错。格式遵循也会影响结果。检测不请求或保存思维链。

严格模式要求最近一次推理检测通过。复测未完成时，旧的通过记录不会用来批准新方法。失败的复测也不会清除之前的低分或指纹冲突。在生成过程中完成的检测会在接收演化请求时重新核对。已存档的方法、聊天和普通工具不受影响。

## 接入与诊断

桌面主进程调用 [evaluate](../desktop/quality/index.mjs)，在一次检测期间固定渠道、模型和思考强度。调用方提供 `query(prompt, { signal })`，以独立、无工具的模型请求返回最终文本，在传输层处理超时、截断标记和取消。调用方负责保存渠道关联与时间。模块不读取服务凭据，报告只返回结构化字段，不携带提示词、原始输出、服务地址或上游异常详情。模型 ID 和复测种子会出现在报告中，请勿使用私密内容作为标识。

- `mode` 为 `reasoning` 或 `fingerprint`。`effort` 默认为 `auto`。可选 `seed` 是 32 位无符号整数，或 1 至 64 位字母、数字、点号、下划线、冒号和连字符组成的字符串。省略时随机生成。
- 同步 `progress({ mode, completed, total })` 从 0 开始，每次请求结束后更新。取消抛出 `AbortError`，不会生成报告。其他正常返回为 JSON 版本 1，公共字段含 `model`、`effort`、`seed`、`suite`、`status`、`reason`、`total`、`completed`、`failed`、`skipped`。`completed` 包含失败的尝试，`skipped` 是剩余未调用数。
- 推理报告返回 `correct`、`score` 和 `cases`。完整报告的 `score` 为正确率乘 100 后四舍五入，未完成时为 `null`。各题状态为 `pass`、`miss`、`failed` 或 `skipped`。
- 指纹报告返回 `valid`、`candidate`、`confidence`、`unknown`、`detected` 和 `match`。概率量程为 0 至 1。`candidate` 是第一候选，`confidence` 是该候选的算法估计值。拒判时这两项可能仍有值，`detected` 为 `null`。只有 `detected` 才表示算法接受归因。`match` 取 `exact`、`family`、`different` 或 `unknown`。比较时忽略大小写及 `openai/`、`anthropic/` 前缀。

| 状态或原因 | 建议 |
| --- | --- |
| `pass` | 本次推理达到阈值，或本次指纹接受且型号一致。按检测类型分别解读。 |
| `review` | `below_threshold` 表示推理低分，`model_difference` 表示指纹接受了另一型号。核对设置并复测。 |
| `inconclusive` | 证据不足。可检查截断、拒答、缓存重复、未知别名或指纹候选优势不足。 |
| `request_failed` | 首次请求未成功为 `failed`，中途请求失败为 `inconclusive`。检查连接、凭据和额度后重新运行。 |
| `scorer_unavailable` | 评分器不可用。构建环境重新执行资源准备，已安装版本可通过重装恢复。资源缺失或校验失败会在请求模型之前停止。 |

## 构建和复核

从 Kea 仓库根目录使用 Node.js 24 或更高版本执行。首次准备会从固定提交下载三个资源，核对字节数和 SHA-256。后续优先复用已验证文件。安装后的应用不需要连接 GitHub 获取评分器。

```sh
node desktop/quality/prepare.mjs
node desktop/quality/prepare.mjs --check
node --test desktop/quality/tests/*.test.mjs
```

离线构建可将 `KEA_MODELTRACE_DIR` 指向该提交的本地检出目录。请保持上游文件原有行尾。PowerShell 可用 `$env:KEA_MODELTRACE_DIR = 'C:\src\ModelTrace'` 设置。常规测试独立验算 100 个种子的 600 道题，也覆盖取消、截断、误判边界、安装资源缺失和恢复。可另行回放上游参考序列。

```sh
export KEA_MODELTRACE_DIR=/path/to/ModelTrace
node desktop/quality/prepare.mjs
node desktop/quality/tests/reference.mjs
```

回放验证 23 个库内档案与 4 种型号声明的处理逻辑，样本来自参考库，无法推算新回答上的准确率。以上测试均不调用真实模型。原始参考序列不随安装包分发。

升级时同步更新 [资源锁](../desktop/quality/assets.mjs)、回放摘要、题组版本和断言，避免跨版本混用统计结果。回退时恢复同一版本的代码与资源锁，重新准备并打包。旧报告保留原有版本标识。
