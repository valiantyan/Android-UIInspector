# 本地 E2E 证据契约与测试执行规范

本文件融合两部分规范：
- **第一部分（AgentScaffold 证据契约与 `e2e-project.sh` 调度）**：规定本地执行 `./scripts/e2e.sh <task-dir>`、`e2e-plan.json` 映射、`evidence/` 证据格式与 `05-e2e-report.md` 防伪校验；CI 不在云端启动真机重跑 E2E，而是逐字节核验报告与证据哈希。
- **第二部分（Android-UIInspector 用例编写与执行红线）**：规定 `@e2e-dev/desktop` / 探针 E2E 用例的 AAA 结构、等待策略、断言优先级、失败分类与反作弊熔断。

---

# 第一部分：本地 E2E 证据契约与调度（AgentScaffold + `e2e-plan.json`）

## 1. 统一执行入口

```bash
./scripts/e2e.sh docs/tasks/<id>-<slug>
```

工作流程：
1. 若 `04-acceptance.md` 包含 `verify: e2e` 项，`./scripts/e2e.sh` 会先清理旧的 `evidence/e2e-results.json`（防残留过期通过记录），随后调用 `./scripts/e2e-project.sh <task-dir>`（委托给 `scripts/e2e_project_runner.py`）。
2. `e2e_project_runner.py` 读取 `<task-dir>/e2e-plan.json`，校验其严格覆盖全部 `verify: e2e` 项后顺序执行所有步骤，落盘非空日志文件与 `evidence/e2e-results.json`。
3. `./scripts/e2e.sh` 调用 `python3 scripts/generate-e2e-report.py <task-dir>`，依据 `04-acceptance.md` 与 `evidence/` 确定性渲染 `05-e2e-report.md`（带 SHA-256 摘要）。

> 混合 `e2e` + `manual` 任务建议：优先完成 `evidence/manual-signoff.json` 签收后再执行 `./scripts/e2e.sh`；若已在当前最终代码上跑通 E2E 且仅后补了人工签收文件，可直接运行 `python3 scripts/generate-e2e-report.py <task-dir>` 重渲染 `05-e2e-report.md`（随后运行 `./scripts/check.sh` 复核）。

## 2. 任务级声明式执行计划（`<task-dir>/e2e-plan.json`）

每个包含 `verify: e2e` 条目的任务目录必须提供 `e2e-plan.json`，声明每个 `AC-xx` 对应的真实 E2E 执行步骤（允许单步覆盖多条 `AC-xx`，避免桌面 App 重复冷启）：

```json
{
  "version": 1,
  "steps": [
    {
      "id": "desktop-adb-window",
      "mode": "desktop",
      "ac_ids": ["AC-01", "AC-02"],
      "test": "tests/adb-command-center.e2e.ts",
      "args": [],
      "pass_patterns": {
        "AC-01": "opens from Launcher",
        "AC-02": "guards destructive actions"
      },
      "summaries": {
        "AC-01": "ADB 命令中心窗口启动与基础命令执行通过",
        "AC-02": "高危命令二次确认拦截通过"
      }
    },
    {
      "id": "probe-smoke",
      "mode": "probe",
      "ac_ids": ["AC-03"],
      "args": ["--pkg", "dev.aui.sample", "--quick"],
      "summary": "JVMTI 探针挂载复用与快照冒烟通过"
    },
    {
      "id": "custom-contract",
      "mode": "command",
      "ac_ids": ["AC-04"],
      "argv": ["cargo", "test", "-p", "inspector-protocol", "--", "--nocapture"],
      "pass_pattern": "test result: ok\\. [1-9]\\d* passed; 0 failed",
      "summary": "协议契约集成测试通过"
    }
  ]
}
```

### 支持的 3 种模式与强制防空跑校验

| 模式 (`mode`) | 执行方式 | 必填字段 | 强制通过校验（严禁仅凭退出码 0 判 PASS） |
| --- | --- | --- | --- |
| `desktop` | 首次命中自动执行一次 `./scripts/build-desktop-app.sh`（可设 `AUI_E2E_SKIP_BUILD=1` 跳过），随后运行 `npx e2e run [test] [args...] --output <tmp>` | `id`, `ac_ids`（可选 `test`, `args`, `pass_pattern`, `pass_patterns`） | 退出码为 0 + 校验 `report.json`：`run.status == "passed"`、`executed >= 1`、`passed == executed`、`failed == 0`、`interrupted == 0`、`skipped == 0`、`flaky == 0` + 0 用例日志扫描 + 可选正则；`args` 禁止传入 `--pass-with-no-tests` 或 `--output` |
| `probe` | 执行 `cargo run -p inspector-app --example e2e -- [args...]` | `id`, `ac_ids`（可选 `args`, `pass_pattern`, `pass_patterns`） | 退出码为 0 + 日志命中 `=== E2E PASSED (target PID <pid> alive) ===` + 0 用例日志扫描 + 可选正则 |
| `command` | 直接执行参数数组 `argv`（禁用 shell 拼接） | `id`, `ac_ids`, `argv`, 以及覆盖全部 `ac_ids` 的 `pass_pattern` 或 `pass_patterns` | 退出码为 0 + 0 用例日志扫描 + 必须命中对应 `pass_pattern` / `pass_patterns[ac_id]` |

通用约束：
- `e2e-plan.json` 必须**精确覆盖** `04-acceptance.md` 中所有 `verify: e2e` 条目（不可遗漏、不可重复、不可包含 `manual` 条目）。
- 日志默认落盘路径：单 AC 步骤为 `evidence/<AC-ID>.log`，多 AC 步骤为 `evidence/<step-id>.log`（也可通过 `log` 自定义，但必须位于 `evidence/` 内且禁止 `..` 与保留清单名）。
- **失败不中断**：某一步失败时记录真实 `FAIL` 状态与原因并继续跑完其余步骤，以便 `05-e2e-report.md` 一次性呈现完整结果矩阵，最终脚本返回非零退出码。

## 3. 证据文件契约与防伪校验

### `evidence/e2e-results.json`（由 `e2e-project.sh` 自动写入，覆盖全部 `verify: e2e`）

```json
{
  "runner": "desktop+probe",
  "command": "./scripts/e2e-project.sh docs/tasks/0001-example",
  "executed_at": "2026-12-30T12:00:00Z",
  "results": [
    {
      "ac_id": "AC-01",
      "status": "PASS",
      "log": "evidence/desktop-adb-window.log",
      "summary": "ADB 命令中心窗口启动与基础命令执行通过"
    }
  ]
}
```

### `evidence/manual-signoff.json`（仅当存在经人工批准的 `verify: manual` 条目时必需）

```json
{
  "results": [
    {
      "ac_id": "AC-02",
      "status": "PASS",
      "verified_by": "@valiantyan",
      "verified_at": "2026-12-30",
      "evidence": "evidence/AC-02-manual.md",
      "summary": "已在真机核验视觉间距"
    }
  ]
}
```

约束与防伪机制（由 `scripts/verify-tasks.py` 机械拦截）：
1. 默认所有 `AC-xx` 必须为 `e2e`；仅在 `02-requirements.md` 与 `04-acceptance.md` 冻结阶段经人工显式批准并填写非占位 `人工豁免理由` 时才允许 `manual`，严禁 Agent 擅自降级。
2. 证据路径必须位于 `<task-dir>/evidence/` 内、真实存在、非空，且不得指向 `e2e-results.json` 或 `manual-signoff.json` 自身。
3. CI 与 `./scripts/check.sh` 会重跑渲染并与 `05-e2e-report.md` 做**逐字节比对**，同时重新校验所有证据文件的 **SHA-256** 摘要、全 `PASS` 状态及 0 用例空跑特征。
4. 高并发 / 时序敏感类 E2E 建议在执行命令中增加多轮校验（如 `e2e run --repeat-each`）并做一次破坏核心不变量的反证测试，确保用例不会永远返回绿灯。

---

# 第二部分：E2E 用例编写、断言与失败处理规范（Android-UIInspector）

## 0. 动手之前
- 查阅项目已安装版本的文档或类型定义（如 `node_modules/e2e/docs` 或对应 `.d.ts` 文件），不凭记忆猜 API。
- 参照项目现有的用例、Fixture 和配置（`tests/*.e2e.ts`、`e2e.config.ts`），沿用已有写法。
- 仅在测试环境运行，禁止连接生产环境；发邮件、支付等外部副作用使用测试替身。

## 1. 结构与隔离（Arrange / Cleanup）
- 遵循 AAA（Arrange / Act / Assert）结构。
- 用例完全独立，支持单跑、重试和并行，不依赖其他用例的执行顺序。
- 复用或通过 `test.extend` 定义 Fixture，为每个用例准备独立数据。
- 造数应包含应被排除的干扰记录（如其他工作区、其他时间段、未完成状态），使排他性断言有意义。
- 在 `afterEach` / `afterAll` 中清理，且只清理本次创建的资源；套件级共享数据只读。
- 用例名直接描述预期业务行为。可独立验证的功能（如生成、下载、发送）拆分为独立用例；需要验证串联结果的业务流程可保留在一个用例中。

## 2. 交互与等待（Act / Wait）
- `agent.act`：一次只描述一个具体的用户意图（如“生成上个月的活动报告”），不写 DOM、组件实现或 test ID，禁止“测试报告”这类宽泛指令；动态值按当前版本文档规范传参。
- 关键业务动作后必须有验证其结果的检查。
- 禁止固定 `sleep` / `waitForTimeout`。
- 等待时选择代表业务就绪的可观测状态，不要只等 loading 消失：
  - 能用 locator 表达的，用 `expect(locator)`（自动轮询）。
  - 等接口或数据值，用 `expect.poll`，按需设置 `timeout`。
  - 只有需要语义判断时才用 `agent.waitFor`（会调用模型）。

## 3. 断言（Assert）
- 优先级：`locator` 断言 / 值断言 / `expect.poll` > `agent.extract` + `expect` > `agent.assert`。
- 预期值来自独立于被测功能的数据源，优先使用本次造入的已知数据，其次是底层 API / DB；禁止从被测页面或被测接口反推预期值。
- 比对前先确认预期数据非空（专门验证空状态的用例除外）。
- 断言要精确且排他：校验关键字段、数量，以及没有多余或跨区数据；禁止“页面看起来正确”之类的模糊断言。
- “上个月”等相对时间，在断言中换算为明确的起止日期和时区。
- `agent.assert` 立即检查当前屏幕且不等待，异步场景必须先等待再断言；它看不到之前的步骤，断言语句须自带完整信息。
- 内容超出一屏时按文档启用探索模式，分页数据逐页校验；`agent.extract` 只读取一次观察结果，使用前确认目标数据完整可见。
- 只证明被检查的对象：页面预览正确不代表下载文件或邮件内容正确，需分别验证。

## 4. 验证
- 写完先单跑当前文件（如 `npx e2e run <文件路径>`），通过后再通过 `./scripts/e2e.sh docs/tasks/<id>-<slug>` 生成正式证据与报告。
- 仅对高风险的纯 AI 断言，在必要时临时改错预期值做反向验证；还原后必须检查 `git diff` 确认无残留改动。

## 5. 失败处理
- 读取 failure traces（步骤、应用日志、agent turns、截图及屏幕快照，以实际可用的为准）和错误码。
- 先分类，再处理：
  - **测试脚本问题**：修改测试。
  - **业务代码 Bug**：保留失败用例并报告，未经授权不修改业务代码。
  - **环境、模型或造数问题**（如 `APP_UNREACHABLE`、`MODEL_UNAVAILABLE`、`SEED_DATA_MISSING`）：报告阻塞原因，不通过改断言绕过。

## 6. 红线与熔断
- 禁止为了通过测试而：删除用例、使用 `skip` / `only`、放宽断言、把预期值改成实际结果、盲目加大超时或重试次数、引入固定 `sleep`。
- 重试后才通过的用例视为不稳定，需说明原因，不算修复完成。
- 同一失败原因最多尝试修复 2 次；仍失败则停止，输出根因分析、trace 关键证据和待确认项。

## 7. 交付说明
- 结束时简明说明：改动了哪些文件、执行了什么命令、运行结果、未覆盖的场景和待确认项。
