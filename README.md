# Vela

<p align="left">
  <img src="assets/icon.svg" alt="Vela icon" width="96" />
</p>

<p align="left">
  <strong>简体中文</strong> | <a href="./README.en.md">English</a>
</p>

<p align="left">
  <img src="https://img.shields.io/badge/Tauri-v2-24C8DB?logo=tauri&logoColor=white" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/Rust-Stable-000000?logo=rust&logoColor=white" alt="Rust" />
  <img src="https://img.shields.io/badge/React-19-61DAFB?logo=react&logoColor=black" alt="React 19" />
  <img src="https://img.shields.io/badge/Platform-macOS%20%7C%20Windows%20%7C%20Linux%20Server-4A90E2" alt="Platform" />
  <img src="https://img.shields.io/badge/Privacy-Local--First%20%26%20Zero%20Telemetry-10B981" alt="Privacy" />
  <img src="https://img.shields.io/badge/License-MIT-F59E0B" alt="MIT License" />
</p>

**Vela** 是一款面向 **macOS**、**Windows** 与 **Linux 服务器** 的本地 AI 客户端管理工具与高可用 API 网关（基于 **Tauri 2 + Rust + React 19** 构建）。

针对日常同时使用 **Codex**、**Claude Code**、**Grok Build**、**DSH**、**Antigravity**（App 与 `agy` CLI）及 **pi**（`pi-coding-agent`）的开发者，Vela 提供了一套统一的本地解决方案：集中管理多平台账号与 API 密钥、按客户端独立调度网关流量与故障转移、安全编辑本地配置文件，并提供实时的配额监控与精细化用量账单核算。

> **隐私与安全承诺**：所有账号凭据、API 密钥与配置文件均严格保存在本机当前系统账户的私有目录下（`~/.vela`，权限 `0700`/`0600`）。**零遥测、零云端同步，不向任何第三方或项目服务器上传数据**。Codex 官方直连与第三方 API 的配置隔离仅作用于本机文件层面，不承诺规避上游平台风控。

---

## 核心特性

### 1. 实时配额监控与缓存节省核算（Claude Code、Antigravity & pi）
- **直观的剩余配额展示**：实时呈现 **Claude Code**（`5h`、`7d`、`Sonnet`、`Opus`）、**Antigravity**（`Gemini`、`Claude / GPT` 双轨 `5h` / `7d`）与 **pi** 中 Anthropic（Claude Pro/Max）、ChatGPT Plus/Pro（Codex）订阅登录的各周期剩余配额百分比，并通过状态色与顶部环形指示器突出提示最紧缺的配额周期；在 claude.ai 或桌面版用掉一次 limit reset 等提前重置会被识别，周期内用量从重置时刻起算。
- **Token 构成分析与缓存收益计算**：自动拆解新输入、缓存读取、缓存写入、常规输出与思考（Reasoning）Token 的构成比例，直观展示**缓存命中率**与**思考 Token 占比**，并基于请求当时的历史价格快照，精确核算**由缓存机制节省的估算金额（USD）**。
- **双向增量去重与账单导出**：将网关实时采集的流式指标（首字延迟 TTFT、生成速度 TPS、缓存 TTL 明细、推理 Token、联网搜索计费）与本机各端会话文件增量游标自动关联去重。支持导出精确到秒的 **Claude Code**、**Antigravity** 与 **pi** 核对账单，并支持按截止时间安全清理已结清历史记录。

### 2. 托盘快捷面板与全局休眠控制
- **轻量级托盘快捷操作**：点击系统菜单栏或托盘图标即可呼出独立拆包的快捷面板，支持在 **`Codex` · `Claude` · `agy` · `Grok` · `DSH` · `pi`** 之间快速切换（可在设置中按实例勾选启用的平台，主窗口的客户端切换同步生效），面板状态与主窗口独立记忆、实时同步。
- **就地队列调度与限流管理**：无需打开主窗口，即可在快捷面板中拖拽调整供应商优先级、查看账户余额、就地修改并发上限与 RPM 限流、一键重置熔断状态、逐条重发超过 60 秒的长等待请求，或按平台安全退出后台 CLI 进程。
- **平台冻结与定时恢复**：网关下方的**「冻结」**面板支持六个平台独立管理与定时恢复；**「全局冻结」**继续覆盖全部网关转发。已发送请求先收尾，新请求暂存且暂停网关等待预算；解冻后仍有效的请求继续发送。macOS 防合盖休眠助手仅在全局冻结且全部收尾完成后自动关闭，详情见[面板与系统控制](docs/controls.md)。

### 3. 单端口多客户端网关与无感故障转移
- **单端口令牌分流**：默认监听本地 `127.0.0.1:43721`，通过各客户端独立的本地访问令牌在根路径 `/` 或 `/v1` 精确完成鉴权与路由分流；HTTP、SSE 与原生 WebSocket 全程保持原协议无损透传。
- **Codex 线程亲和与压缩交接**：精准识别 Codex 的真实对话 `thread-id`（自动排除缓存亲和 `session-id` 与空预热请求），支持按供应商独立开启「新线程接管」与「上下文压缩后接管」，按代次原子交接，确保已输出内容不重复回放。
- **pi 共存接入**：pi 没有“当前 provider”，Vela 在 `models.json` 写一个 `vela` 节点（每个模型带自己协议的地址，Responses、Chat Completions、Messages 与 Gemini 四种协议按路径交给协议相符的供应商），在 pi 的 `/model` 里与用户自己的 provider、OAuth 订阅并列；**OAuth 订阅与其他 provider 照常直连，Vela 不转发**。还可**直接接入其他平台的网关**：为 Codex、Claude Code、Antigravity、Grok Build、DSH 各写一个 `vela-<平台>` 节点，请求进入该平台的供应商队列，共用并发、熔断与额度；pi 自己的供应商可从 pi 的 `models.json` 或 CC Switch 导入，可选把 pi 的默认模型设为网关模型；pi 的会话按 session 与协议识别，供应商可开启「新线程接管」。
- **多端点测速与故障策略**：每家供应商支持配置 1 个主地址与最多 8 个备用 `base_url`，支持发起免凭据响应头延迟探测并自动优选最快可达节点；内置结构化错误分类引擎，可从日志中的上游错误直接加入自定义故障规则。
- **压缩、辅助与网络搜索请求分流、无尽模式**：Codex 与 Claude 供应商可单独承接压缩请求和辅助请求（自动审批、标题、摘要、记忆等），Codex、Claude 与 Grok 供应商可单独承接网络搜索请求，并为它们指定模型与思考强度；DSH 供应商可单独承接 `web_search`、`web_fetch` 工具的搜索与抓取请求（接入期间由 Vela 把这两个工具指向本机网关，按次计费）；压缩、辅助、搜索、抓取、普通五条队列互相隔离，各按列表顺序接力，有供应商承接的请求只在承接者之间流转。无尽模式把暂时性失败留在网关内，按风控、限流、普通三类间隔在原供应商重试，间隔随供应商压力伸缩，详情见[网关调度与故障转移](docs/gateway.md)。

### 4. 多平台账号管理与双模式配置中心
- **集中式账号管理**：
  - **Codex**：支持浏览器 OAuth、设备码登录、指定账号无损刷新、官方直连模式，以及 Codex / Sub2API / CLIProxyAPI / CC Switch 格式的批量导入与导出。
  - **Antigravity**：自动识别在 App 内登录的 OAuth 账号，支持多账号一键切换、重命名与删除；`agy` CLI 与 App 共用同一份登录，有 `agy` 会话在运行时会提示。
  - **pi**：自动收录 pi 里 `/login` 的各 provider 登录（OAuth 与 API Key），按 provider 分组切换；切换只换 `auth.json` 中该 provider 的一项，pi 的下一个请求即用新账号，无需重启；支持重命名、拆分误并的账号与 Vela 格式导入导出；Google AI Ultra 登录趁令牌有效向 Google 查一次账号与邮箱，重新 `/login` 不会多出账号。Vela 不代办登录、不续期令牌。
- **可视化表单 + 代码双模式编辑**：
  - **Claude Code**（`settings.json`）与 **Antigravity**（App 的 `config.json`、CLI 的 `settings.json`）提供分组可视化表单与 JSON 树双模式同步编辑，**无损保留未知自定义字段与插件配置**，内置敏感值遮蔽、脱敏 Diff 预览与一键「恢复上次配置」。**pi** 的 `settings.json` 与 `models.json` 同样提供可视化表单与 JSON 双模式，`models.json` 保留 `//` 注释与尾逗号，网关写入的 `vela` 与 `vela-*` 节点只读；`auth.json` 只显示登录摘要。
  - **Codex / Grok Build**（`config.toml`）与 **DSH**（YAML patch）在语法高亮、即时校验与外部修改冲突保护之外，同样提供可视化设置：常用项分组成表单，其余键以结构树呈现，`true` / `false` 与 `0` / `1` 一律显示为开关，保存时只改动所编辑的键。

### 5. 供应商直连测试与模型指纹归因
- **直连流式测试与离线指纹归因**：支持按供应商独立发起流式对话测试、[ModelTrace](https://github.com/Hanmo123/ModelTrace) 与 [LM Detector](https://github.com/Ikaleio/dubias)（`lmfpd`）模型指纹挑战及可选分词器探测。所有参考库比对与闭集统计归因评分均在本地离线完成，不经过上游项目的在线代理服务。
- **自适应定时巡检**：支持按固定周期巡检，或根据近一小时的实际业务请求量动态调整巡检间隔（5–30 分钟，零调用时自动暂停）。当统计归因结果触发本地预设的降级判定规则（支持严格/宽松模式）时，自动标记该节点并移出可用路由队列。

### 6. 原子级配置事务与紧凑型本地存储
- **跨文件事务自愈机制**：所有客户端配置的接管与还原均通过本地私有事务日志（`gateway-recovery.json` 等）与乐观锁版本校验执行；即便遭遇进程异常中断，下次启动时也会在加载服务前自动完成事务回滚或补齐，绝不污染用户原有配置。
- **Zstd 字典压缩 SQLite 存储**：用量数据库采用计量列分离、内容摘要共享定价快照与带校验和的 Zstd 字典无损压缩（常规诊断正文 7 天归档，30 天收敛为按日汇总），将主数据库与 WAL 体积常态维持在约 `80 MiB`。

### 7. 应用内更新与 Agent 版本管理
- **应用内直接更新**：自动或手动检查到新版本后，在设置页查看发布说明，一键下载、以内置公钥验证签名并安装，完成后自动重启为新版、网关按原状态恢复；失败时保留当前版本，详情见[面板与系统控制](docs/controls.md)。
- **一键检测平台 Agent 更新**：在设置页一次列出所选实例上 Codex、Claude Code、`agy`、Grok Build、DSH 与 pi 的已装版本、最新版本与安装来源，按各自的通道比较；来源明确的可一键执行该 CLI 自己的更新命令并复核版本，其余给出可复制的命令。

---

## 客户端支持矩阵

| 客户端 | 快捷面板标识 | 默认本地网关入口 | 接入与认证机制 | 配置编辑支持 | 用量采集与配额透视 |
| --- | --- | --- | --- | --- | --- |
| **Codex** | `Codex` | `127.0.0.1:43721/v1` | Bearer 或 API Key 跨文件事务接管；ChatGPT OAuth 账号库与官方直连；可一键接管模型列表 | `config.toml` 语法校验、受管字段保护与备份恢复 | 网关实时计量 + 本机活跃/归档会话双向去重 |
| **Claude Code** | `Claude` | `127.0.0.1:43721` | `settings.json` 环境变量接入；供应商可用 Vertex AI Key | `settings.json` **可视化表单（5 分组）+ JSON** 双模式 | **官方 5h/7d/Sonnet 剩余配额百分比** + 主/子代理会话去重 + **账单导出** |
| **Antigravity** | `agy` | `127.0.0.1:43721`（仅 `agy` CLI；App 直连不经网关） | 在 shell 启动文件写入 `agy` 函数接入网关，Gemini API Key 或 Vertex AI Key 供应商；App 自动识别 OAuth 账号并多账号切换 | App `config.json` 与 CLI `settings.json` **可视化表单 + JSON** 双模式 | **Gemini & Claude/GPT 双轨剩余配额百分比** + 网关计量与 App / CLI 会话去重 + **账单导出** |
| **Grok Build** | `Grok` | `127.0.0.1:43721/v1` | 独立受管 API 模型接入，保留原生官方 OAuth 模型自由切换；可一键接管模型列表 | `config.toml` 校验与 `endpoint.env` 导入预览 | 网关实时计量 + 原生多模型按轮次独立统计 |
| **DSH** | `DSH` | `127.0.0.1:43721/v1` | Chat Completions 协议；全 profile 事务同步与官方模型目录映射；可接管 `web_search` / `web_fetch` 工具 | `desktop` / 各 profile YAML patch 编辑与恢复 | 网关实时请求、模型调用与搜索／抓取按次计量 |
| **pi** | `pi` | `127.0.0.1:43721/v1`（Responses、Chat Completions）、`127.0.0.1:43721`（Messages）、`127.0.0.1:43721/v1beta`（Gemini） | `models.json` 的 `vela` 节点，四种协议按模型分派，另可接入其他平台网关（`vela-<平台>` 节点）；与 pi 自己的 provider、OAuth 订阅共存（订阅不经网关）；可从 `models.json` 与 CC Switch 导入供应商；`auth.json` 多账号切换 | `settings.json` / `models.json` **可视化表单 + JSON** 双模式，`auth.json` 只读摘要 | 网关计量 + 本机 session 去重（含接入其他平台的请求）；Anthropic / ChatGPT 订阅登录的官方额度、Google AI Ultra 本机用量 + **账单导出**；日志页读取 pi 会话里的错误 |

---

## 系统架构概览

```mermaid
flowchart LR
  subgraph Clients["本机 AI 客户端"]
    Codex["Codex"]
    Claude["Claude Code"]
    Grok["Grok Build"]
    DSH["DSH"]
    AG["Antigravity\n(App / agy CLI)"]
    PI["pi"]
  end

  subgraph Core["Vela 核心引擎 (Tauri 2 / Rust)"]
    GW["共享回环网关\n127.0.0.1:43721"]
    Watch["原子配置事务与文件监听"]
    Sync["会话增量同步与配额采集"]
    DB[("SQLite 用量库 (Zstd)\n+ 私有凭据与事务快照")]
  end

  subgraph UI["按窗口动态拆包前端 (React 19)"]
    Main["主窗口 (AppEntry)\n账号 / 配置 / 网关 / 用量 / 日志"]
    Quick["托盘快捷面板 (QuickEntry)\nCodex · Claude · agy · Grok · DSH · pi"]
  end

  Upstreams["上游 API 供应商集群"]
  Direct["pi 的 OAuth 订阅与其他 provider"]

  Codex & Claude & Grok & DSH & AG & PI -->|"独立本地令牌 (HTTP / SSE / WS；Antigravity 仅 agy CLI；pi 仅 vela 节点，接入其他平台经该平台的 Key)"| GW
  GW -->|"故障策略 / 线程亲和 / 多端点优选"| Upstreams
  PI -->|"直连，不经网关"| Direct
  Codex & Claude & Grok & DSH & AG & PI <-->|"原子事务写入 / 变更监听 / 只读采集"| Watch & Sync
  GW & Sync --> DB
  Main & Quick <-->|"可见窗口按需 IPC"| Core
```

---

## 安装与完整性校验

请从 [GitHub Releases](https://github.com/lich13/vela/releases) 下载对应平台的安装包：

- **macOS（Apple Silicon）**：`.dmg` 磁盘映像（采用 ad-hoc 签名；首次打开如遇系统拦截，请按 macOS 提示在「系统设置 → 隐私与安全性」中确认打开）。
- **Windows（x64）**：NSIS `.exe` 安装程序（SmartScreen 提示时选择确认运行即可）。升级时直接运行新版安装程序即可覆盖安装，无需先卸载，设置与数据均会保留。卸载时勾选“删除应用数据”会先还原被接管的客户端配置，再删除 `~\.vela`。

- **Linux 服务器（x86_64，glibc 2.35 及以上）**：`vela-server_<版本>_x86_64-linux.tar.gz`，无界面，解压后 `sudo sh ./install.sh` 安装为 systemd 服务，由本机 app 经 SSH 控制，见 [docs/server.md](./docs/server.md)。

下载后建议使用同一 Release 附带的 `SHA256SUMS` 文件校验安装包完整性：

```sh
# macOS
shasum -a 256 -c SHA256SUMS --ignore-missing
```

```powershell
# Windows PowerShell
Get-FileHash .\Vela_*.exe -Algorithm SHA256
```

v0.61.0 起可在设置页“检查更新”中直接完成应用内更新（下载、签名验证、安装并重启）；v0.60.0 及更早版本需手动安装一次 v0.61.0。Release 中的 `*.app.tar.gz`、`*.sig` 与 `latest.json` 供应用内更新使用，手动安装仍使用 `.dmg`／`.exe`。

历史版本演进详见 [发布说明 (RELEASE.md)](./RELEASE.md)。

---

## 快速上手

1. **配置并启用网关**：打开主窗口进入「网关」页，选择目标客户端（Codex / Claude Code / Antigravity `agy` / Grok Build / DSH / pi），添加上游供应商并设置队列顺序、并发数与 RPM 上限；打开网关开关后重启对应客户端即可生效（运行期间切换供应商仅作用于新请求，不中断已有流式响应）。pi 不必重启：启用后在 pi 的 `/model` 里选择 `vela/<模型>`。
2. **使用托盘快捷面板**：点击系统菜单栏或托盘图标唤起快捷面板，在 **`Codex` / `Claude` / `agy` / `Grok` / `DSH` / `pi`** 之间一键切换，随时调整路由顺序、查看余额、重发长等待请求或开启「全局冻结」。
3. **监控配额与导出账单**：在「用量」页切换至 **Claude Code**、**Antigravity** 或 **pi** 视图，实时查看各周期剩余配额百分比、Token 构成、缓存命中节省金额与会话消耗排行，或点击「导出账单」生成核对账单。
4. **双模式安全改配**：在「配置」页使用可视化表单或代码编辑器维护客户端配置，保存前可通过「查看改动」核对脱敏差异，误操作可随时点击「恢复上次配置」进行回滚。

更多专题文档：
- [设计系统与交互规范 (DESIGN.md)](./DESIGN.md) · [隐私与安全边界 (PRIVACY.md)](./PRIVACY.md)
- [客户端接入与配置 (docs/clients.md)](./docs/clients.md) · [网关调度与故障转移 (docs/gateway.md)](./docs/gateway.md)
- [快捷面板与系统控制 (docs/controls.md)](./docs/controls.md) · [用量核算与计价口径 (docs/usage.md)](./docs/usage.md) · [数据目录与事务恢复 (docs/data.md)](./docs/data.md) · [服务器版与实例切换 (docs/server.md)](./docs/server.md)

---

## 本地构建与开发

### 环境要求
- **Node.js** & **pnpm**：使用当前稳定版（建议启用 `--frozen-lockfile`）
- **Rust**：稳定版工具链（见 [rust-toolchain.toml](./rust-toolchain.toml)）
- **系统依赖**：参见 [Tauri v2 Prerequisites](https://v2.tauri.app/start/prerequisites/)

### 常用验证命令

```sh
# 1. 安装前端依赖
pnpm install --frozen-lockfile

# 2. 前端单元测试、类型检查与生产构建
pnpm test
pnpm build

# 3. Rust 单元测试、Clippy 静态检查与格式校验
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
```

- **隐私与网络边界**：详细规范见 [PRIVACY.md](./PRIVACY.md)。
- **Dependabot 与依赖策略**：每周一自动检查 Cargo、npm 与 GitHub Actions 的兼容 `minor/patch` 更新（自动忽略跨主版本破坏性升级，前端合并为单一 `frontend-compatible` 组以避免锁文件冲突）。
- **安全漏洞报告**：发现安全问题请通过 [GitHub Security Advisories](https://github.com/lich13/vela/security/advisories/new) 私下报告。

---

## 开源致谢与免责声明

### 第三方开源致谢
- **模型指纹检测算法与公开参考库**：
  - **[ModelTrace](https://github.com/Hanmo123/ModelTrace)**（衍生自 [xqy2006/ModelTrace](https://github.com/xqy2006/ModelTrace)，MIT License，Copyright (c) 2026 xqy2006）：提供长整数序列挑战设计、Hellinger 统计归因算法参考及 `unified_bank.json` 公开指纹参考库。
  - **[LM Detector](https://github.com/Ikaleio/dubias)**（`lmfpd`，MIT License，Copyright (c) 2026 xqy2006）：提供离线指纹挑战与评分 Rust SDK（`lmfpd`）、分词器后验探测算法参考及公开模型参考数据包。
- 完整的第三方开源组件清单、算法移植说明及许可证原文详见 [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md) 与 [licenses/](./licenses/) 目录。

### 模型指纹与「降智」检测免责声明
1. **统计归因性质（非真伪鉴定）**：ModelTrace 与 LM Detector 的输出本质均为**当前内置／公开参考库内的闭集统计分布排序（Closed-set Statistical Attribution）**，并非密码学意义上的模型身份认证或官方签名验证。未收录于参考库的新模型也会被匹配至分布最相近的已知候选；模型微调／量化、采样参数、系统提示词、上下文环境及网关后处理均可能显著影响匹配分数与排名。
2. **不评价任何服务商**：所有测试均由用户在本地自行配置并发起，仅用于辅助本机网关路由调度，**不构成对任何第三方 API 服务商、中转站或渠道的模型真实性认定、服务质量背书或欺诈指控**。请勿将本软件的测试结果、排名置信度或「降智」标记作为投诉、退款、索赔、公开指控或任何法律争议的依据。
3. **上游项目责任切割**：ModelTrace 与 LM Detector 仅提供底层挑战、统计评分算法与公开参考数据；Vela 中的「严格／宽松降智判定规则」及「自动移出路由队列」策略均由 Vela 独立定义与执行，与两个上游项目及其作者无关。上游项目作者及本项目作者均不对任何检测结果或由此引发的争议承担任何直接或间接责任。
4. **费用与合规责任**：直连测试、分词器探测与定时巡检直接使用用户配置的凭据向目标端点发起请求，不经过任何第三方检测代理；由此产生的 API 额度消耗及是否符合目标服务商的使用条款（ToS）由用户自行承担。

---

## 社区

问题反馈与功能建议请使用 [GitHub Issues](https://github.com/lich13/vela/issues)。

感谢 [LINUX DO](https://linux.do) 社区提供开放、友善的技术交流平台。

---

## 许可证

[MIT License](./LICENSE)。本项目为独立开源项目，与 OpenAI、Anthropic、xAI、Google 等厂商及所接入的第三方开源项目无任何隶属或合作关系。
