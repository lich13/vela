# 客户端网关与调度

## 故障策略

进入对应客户端的“故障策略”，按“限流与容量”“额度与认证”“服务与网络故障”三组调整等待、冷却、重试和熔断参数，“服务与网络故障”组另有“断网探测与暂存”开关及其“探测次数”“断网时静默”，Claude 的同组还有“传输中静默”；参数由当前客户端共享，点击保存后生效，发生版本冲突时保留输入，可明确重试。同一处列出该客户端的自定义规则，可编辑或删除。

日志中上游错误的详情提供“加入故障规则”，带入该日志的客户端和已有错误字段。应用不再提供粘贴报错查找策略的搜索框和内置规则目录。

## 模型目录与本地列表

供应商保存成功后会获取一次模型目录并写入应用数据目录的 `provider-models.json`。面板打开只读缓存；“刷新模型”才访问供应商。查询失败保留上次成功结果，地址、凭据或协议变化后的结果只作为过期参考。缓存损坏时提示可手动刷新，业务转发继续工作。

客户端认证和运行状态检查完成后，`GET /v1/models` 与 `GET /models` 可返回当前队列供应商的精确模型 ID 并集。白名单优先，未设置白名单时使用有效缓存；按完整 ID 去重并保留队列顺序。Claude 返回 Anthropic 列表并支持 `limit`、`after_id`、`before_id` 分页。Codex 的普通列表请求、非 Codex 客户端带 `client_version` 的请求、模型详情子路径和空并集继续透传；本地列表不进入业务并发、RPM 或用量。

### 接管模型列表（Codex／Grok）

Codex 与 Grok 的“高级设置”里各有一个“接管模型列表”开关，默认关闭。开启后，Vela 把当前队列的模型并集写进客户端自己的模型选择器，网关关闭、Vela 退出或下次启动恢复时撤回。写入失败不影响网关启停，原因显示在开关下方。

- **Codex**：网关运行期间，Vela 在 Codex 目录写入 `vela-models.json`，并在 `config.toml` 顶层写入 `model_catalog_json` 指向该文件。Codex 只在启动时读取这个文件，开关切换或队列模型变化后需要重新打开 Codex（Vela 不会自动重启 Codex）；Codex app 只显示前 100 个模型。`config.toml` 顶层或当前 profile 已有其他 `model_catalog_json` 时不覆盖，并提示原因。网关关闭时只移除这一行，文件保留到下次启动；关闭开关时两者都移除。
- **Grok**：为并集中的每个模型写一张 `[model."vela/<模型 ID>"]` 表，内容复制自 `[model.vela]`，只改 `model`、`name` 和已知的 `context_window`；只列出与当前 API 协议相同的供应商的模型。网关关闭后这些表随 `[model.vela]` 一起改回直连供应商，仍可在 Grok 中选择。关闭开关时移除全部 `vela/` 表，`[models]` 中指向它们的选择改回 `vela`。

Codex 的开关打开后可选“列表来源”：默认“队列模型”按下一段生成；选“官方最新列表”时，`vela-models.json` 的内容就是 openai/codex 仓库 `codex-rs/models-manager/models.json` 的原文，不合并队列模型、models.dev 或手动参数，队列里官方没有的模型不会出现在选择器中。官方列表保存在 Vela 数据目录的 `codex-models.json`，仅在选用期间每天下载一次（每小时检查是否到期，直连 `raw.githubusercontent.com`，上限 8 MiB，须为含非空 `slug` 的 Codex 目录），内容变化后重写文件，仍需重新打开 Codex 生效。下拉下方显示当前官方列表的模型数、版本（内容 SHA-256 的前 8 位）和最近更新时间（最近一次下载成功的时间，内容未变也会更新），“立即更新”不等到期直接下载一次。下载失败保留上次内容并在该行显示原因；从未下载成功时改用队列模型，并在开关下方提示原因。`model_catalog_url` 的目录请求不受此选项影响。

Codex 目录内容：队首供应商返回 Codex 格式目录时，同名条目原样沿用（推理档位为空或只有 `none` 时补为 low／medium／high，显示名等于模型 ID 时换成 models.dev 名称），没有的模型复制该供应商的一个条目并改写模型 ID、显示名、上下文窗口和推理档位。队首供应商没有 Codex 格式目录时，每个模型使用 Codex 对未知模型的默认参数和内置指令。写文件时供应商暂不可达，沿用上次写入的条目。

`model_catalog_url`：仍可在 `[model_providers.<id>]` 表内（不是顶层）设置 `model_catalog_url = "http://127.0.0.1:43721/v1/models"`，Codex 带 `client_version` 读取同一份目录，上游目录按供应商缓存 5 分钟，3 秒内无响应或上游返回 5xx／429 时请求按原样透传。Codex 对使用 Bearer Token 的供应商是否读取这个地址由它自己的功能开关决定，Codex app 可能不读取；本机使用建议改用上面的开关。

Claude Code 的模型发现需要用户手动设置 `CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY=1` 后重新打开模型选择。Claude Code 会自行过滤和合并选项，网关返回的每个 ID 不保证在客户端界面逐项出现。

## 供应商链接导入

CC Switch 的 `app` 仅用于预选目标，`apiFormat` 用于预选兼容协议；未知或 Gemini 来源也可选择目标平台。Codex 使用 Responses，Claude Code 使用 Messages，Grok Build 可选 Responses／Chat Completions／Messages，DSH 使用 Chat Completions，pi 可选 Responses／Chat Completions／Messages／Gemini（默认 Responses）。切换平台保留兼容协议，否则采用默认协议；不会转换上游接口。确认只保存供应商，保留队列、取消、重复检查和配置冲突重试。

## DeepSeek Harness

网关工具栏的 DSH 接入面板默认打开 `desktop` profile，并记住用户最后主动选择的 profile。DSH 固定使用 `openai-completions`；发现其他协议时会明确提示先修改供应商协议。点击“导入并接入”会读取全部有效 profile、供应商和对应凭据，优先 desktop、补充其他 profile，重复连接复用已有供应商并保留名称、顺序和手动映射。路由使用共享监听和本地 token，业务请求和响应字节保持原样。

DSH 修改有效 profile 的 YAML 时保留注释、未知字段、其他 provider 和标签，不执行动态脚本；本次要改动的映射若是跨行的 flow 写法，会改为多行 YAML 映射，条目之间的注释随条目保留（最后一个条目之后单独成行的注释除外），本次不改动的映射保持原文。客户端固定展示 `deepseek-flash`（DeepSeek-V4.1-Flash）和 `deepseek-v4-pro`（DeepSeek-V4-Pro），每家供应商分别编辑 Flash／Pro 的实际模型 ID，支持下拉和手填；空映射表示该供应商不承接对应入口。供应商 token 不写入客户端；本地 token 只写入 DSH 的私有 `.env` 和版本正确的 `.credentials.yaml` 引用。外部修改会保留现场并提示。

接入会把各 profile 的新会话默认供应商设为 `vela`。之后在 DSH 里把某个 profile 的默认改到别处（官方 Key `deepseek-official`、官方账号 `deepseek-account` 或其他供应商），是用户自己的选择，不算外部修改：

- **怎么判断**：按 profile patch、home patch、旧版 `settings.yaml` 逐层合并后的实际默认供应商判断，哪一层都没有指定时取 DSH 出厂的 `deepseek-official`（DSH 选回出厂默认时会直接删掉这一行；这一行还在但没有配置内容时同样按没有指定处理）。默认模型配置里有内容却没有写供应商时，线路无法判断，线路列表在该 profile 一行提示“DSH 默认模型配置未指定供应商，无法判断新会话的线路”。结果不是 `vela`（包括无法判断），这个 profile 就算已改走；在 home patch 或 `settings.yaml` 里改默认同样算，对受它影响的 profile 一并生效。
- **改走之后**：Vela 不把默认改回 `vela`，停用、退出和下次启动恢复也不还原或重写用户改过的这一项（默认是被 home patch 或 `settings.yaml` 盖过、profile 里 Vela 写的那一行还在时，停用照常还原那一行；那一行已经不再写着 `vela` 的，包括只剩 `id` 的，停用不往里写回接入前的供应商）；`vela` 路由保留，网关照常运行，随时可以在 DSH 里选回来。同时撤回这个 profile 的搜索／抓取设置（见“DSH 的搜索与抓取”）。其他 profile 各按自己的默认判断，不受影响。
- **切回 `vela`**：重新视为跟随网关。后台轮询只把这个 profile 的搜索／抓取设置按原规则重新写入，不重写 `vela` 路由，也不改任何一层的默认供应商：
  - 切回是在 home patch 或 `settings.yaml` 里做的，profile 自己那一行里用户选的供应商原样保留，停用和退出时也不还原它。
  - 离开期间对路由里不受保护的字段（重试、超时、`compat` 等）做的手动调整不会被覆盖；在 `llm-pi-ai` 那一行里新增的其他供应商是用户的，停用时只移除 `vela`。
  - 各 profile 分别处理：某个 profile 有外部修改，只有它自己不写入并记诊断日志，不妨碍其余 profile。
  - 路由和默认的重写只发生在完整同步时：保存设置或模型映射、启用、启动恢复、网关页的“同步 DSH”和接入面板的“同步”（搜索／抓取设置尚未同步时，其他编辑也会触发）。届时仍跟随网关的 profile，各层的默认都会重新设为 `vela`，包括上面保留下来的那一行。
- **何时处理**：Vela 运行期间随后台轮询检查已接入 profile 的 patch、home patch 和 `settings.yaml`（窗口可见时约 2 秒一轮，否则约 10 秒），文件有变化才处理，不需要重启或再点“同步”；一轮处理期间文件又有变化的（包括这一轮自己的写入），下一轮再检查一次，没有可写的就不再写；写入失败的只记诊断日志，这些文件再有变化时重试。启动恢复、保存模型映射、启用、停用、退出还原和“仅为 pi 开启”时按同一规则判断。
- **仍算外部修改的**：`vela` 路由的地址、协议、凭据引用或模型目录被改动，以及 `.env`、`.credentials.yaml` 里的本地 token 引用被改动，照旧保留现场并提示。home patch 或 `settings.yaml` 整个被删除时，只有其中原本写有 `vela` 路由的才算外部修改；只指定过默认供应商的，按用户撤掉了这一层的默认处理，不妨碍判断改走、撤回搜索／抓取设置和停用，停用也不重建这个文件。配置页（Vela 自己的编辑器）在接入期间仍不允许改动受管的默认供应商，要改请在 DSH 里改。
- **同步与重新接管**：网关页的“同步 DSH”保留已改走的 profile，照常更新它的 `vela` 路由，但不把默认设回 `vela`。在接入面板里确认“同步”才是明确的重新接管，会把全部 profile 的默认重新设为 `vela`，包括已改走的。所选实例早于 v0.65.0 时没有这一区分：网关运行中、且有 profile 的新会话不走网关时，点“同步 DSH”改为打开接入面板，由你确认。
- **停用或退出之后改的默认**：Vela 没有接管期间，在 DSH 里把某个 profile 的默认明确改到其他供应商的，下次启动恢复或启用时不改回 `vela`：该 profile 照常接入并更新路由，默认留在你选的地方。
- **停用时的默认行**：停用、退出还原默认行时，接入前和 DSH 自带配置里都没有可还原的供应商的，不会留下一条有配置却没有供应商的默认行：这一行是 Vela 接入时新建的就整行删除（之后加在这一行的 `reasoningEffort` 等随之删除），新会话回到 DSH 出厂默认；接入前就有的行把 `provider`、`model` 还原为接入前的值，接入前没有 `config` 的移除 `config`。
- **限制**：Vela 没有运行时选回 DSH 出厂默认（DSH 会删掉这一行），或选回停用时还原出来的那一家，与停用还原的结果无法区分，下次启动恢复或启用时仍会设为 `vela`。默认写在 home patch 或 `settings.yaml`（各 profile 共用）时同样判断：停用期间在那里明确改到其他供应商的不改回，网关页的“同步 DSH”也不改写这一处的默认，新加入的 profile 只在自己的 patch 里设默认；改回停用时还原出来的那一家或删掉这一处的默认，同样无法区分。

DSH 网关页在操作行下方以“各 profile 新会话线路”逐个列出 profile 的新会话线路：网关、官方 Key、官方账号或其他（带供应商名），无法判断的在该行写原因；所选实例早于 v0.65.0 时没有这份列表。线路指向 `api.deepseek.com` 的（包括没有 `baseURL` 的内置 `deepseek` 与 `deepseek-official`）一律显示为官方 Key，即使这把 Key 同时是 Vela 的某家供应商。已知限制：

- 后台轮询只在网关运行期间，随已接入 profile 的 patch、home patch 和 `settings.yaml` 的变化更新这份列表；其他时候以打开或刷新页面时读到的为准。
- 没有挂模型插件的 bundle（`sdk-minimal`），以及 `deepseek-official` 的地址被 `llm-deepseek` 那一行或 `DEEPSEEK_BASE_URL` 改到别处的情况不作识别，仍按上面的规则显示。

DSH 网关除对话外还转发 DeepSeek 的搜索、抓取、文字识别（OCR）、语音识别、语音合成与文件接口，见“DSH 的搜索与抓取”和“DSH 的文字识别、语音与文件”。

主面板与快捷面板分别记住六个平台的选择，切换视图不改变实际连接。供应商、队列、并发、熔断、模型限制、额度缓存及启动恢复按客户端隔离，供应商请求统一直连。六个网关可同时运行。

## 上游连接

DNS、TCP 和 TLS 握手共用故障策略中的连接时限，TLS 不重新计时；TLS 握手超时归为连接超时，证书与协议校验失败在日志中仍单独记录为 TLS 失败，但重试、熔断计数和返回给客户端的错误都与连接失败相同。双栈地址使用 300ms 回退间隔，首选地址族连接未完成时尝试另一地址族；同族地址分摊 DNS 完成后的剩余连接时间。只解析一次并检查全部地址的网关回环风险，全部直连，业务请求只向最终选中的连接发送一次。每轮等待与重试预算、输出后的静默限制和禁止重放规则保持有效。连接失败后是否先探测网络、网络不通时是否暂存请求，由故障策略的“断网探测与暂存”决定，见 Codex 一节的“故障策略”。

## 共享监听

默认共享 `127.0.0.1:43721`。Codex、Grok 和 DSH 使用 `/v1`，Claude 与 Antigravity 使用根地址，pi 按模型的协议分别使用 `/v1`、根地址或 `/v1beta`（见“pi”）；请求按客户端独立令牌精确分流，包括 Grok 也支持的 `/v1/messages`，不根据模型或协议猜测客户端。支持 `Authorization: Bearer`、`x-api-key` 和 `x-goog-api-key`；同时提供时必须匹配同一客户端，重复或不匹配的认证头返回 401。

地址必须携带本客户端的本地令牌；缺失、错误或同时匹配多个客户端时返回 401，不会兜底交给 Codex。Bearer 认证方案名称不区分大小写，令牌本身仍须精确匹配。

共享端口保存在 `gateway-listener.json`（版本 2），高级设置只有在全部网关停止时才允许修改。文件缺失时继承已有 Codex 配置端口，新安装使用 43721。

首次启用先绑定端口再提交配置；停用一个客户端只终止其请求，其他客户端继续服务，最后一个停用后释放端口。

### 访问 Key

每个客户端网关除了自己的本机 Key（接管时写进客户端配置的那一把）还可以发放访问 Key，供其他工具或其他人使用这个客户端的供应商队列。在网关页的“访问 Key”折叠区添加并命名；Key 由 Vela 生成，点“复制”写入本机剪贴板，界面不显示明文。

- 用法与该客户端自己的请求相同：同一个地址（Codex、Grok、DSH 带 `/v1`，Claude 与 Antigravity 用根地址，pi 按协议）、同样的三种认证头、同样的协议和模型；请求进入该客户端的供应商队列，共用并发、冷却、额度与接管规则。
- 监听仍只在 `127.0.0.1`。要让其他机器使用，请自备反向代理或隧道把请求转到本机端口，HTTPS 由代理负责。持有 Key 即可使用该客户端的全部供应商额度，请只发给信任的对象。
- 访问 Key 的可用范围与本机 Key 相同：所属客户端经网关能访问的接口它都能访问，包括文件、上传、已保存的响应（`/files`、`/uploads`、`GET /responses/{id}`）、嵌入、图像等接口和 Responses 以外的 WebSocket 连接，这些请求用的是供应商账号的凭据。所属客户端本来就不接受的路径同样返回 404，例如对 Antigravity 的 Key 请求 `/v1/responses` 或 `/v1/files`（Gemini 的文件只在 `/v1beta`、`/v1alpha` 下，见“图片、向量、文件与缓存接口”）；上游返回的错误仍按既有的重试和换商规则处理。v0.44.0 只放行生成、压缩、搜索、Token 计数和读取模型列表，其余返回 403；v0.45.0 起没有这份清单，升级后已经发出的 Key 同时放宽，不想放宽的请在升级前删除。
- 用量的记法与本机 Key 相同，只是记在这把 Key 名下：读取模型列表、文件、上传和已保存的响应不留记录，网关就地应答或在转发前拒绝的请求（如 Antigravity 的指标调用）也不留；额度／余额查询（`GET /v1/usage`、`GET /v1/dashboard/billing/…`，v0.64.0 起）照常转给供应商、结果原样返回，但不记入用量，旧记录的清理见[用量](usage.md)的“计量与请求表”；其余发到供应商的请求在开启用量记录时各留一条，Responses 以外的 WebSocket 连接记为一次请求，连接里逐帧的 Token 不统计。唯一的区别是 Gemini 的 Token 计数：本机 Key 不记，访问 Key 各记为一次请求、不计 Token。
- 名称 1–120 个字符，同一客户端内不能重复。重命名不换 Key，已发出去的继续可用，用量也继续记在同一把 Key 下。
- 删除立即生效：新的请求和新的 WebSocket 握手返回 401；已建立的 Responses WebSocket 在下一轮开始前被关闭；正在进行的那一次响应照常结束并记账。Responses 以外已经建立的 WebSocket 连接由网关原样转发，不会因删除而断开，到任一端关闭或该客户端网关停用为止。网关运行中、客户端配置被外部修改时也可以删除。添加、重命名和删除都不改客户端的配置文件，也不影响正在使用的上游连接。
- 每把 Key 的请求数、Token 和估算费用分开统计，见[用量](usage.md)的“按 Key 统计”。访问 Key 没有额度上限、到期时间或单独倍率。
- pi 接入其他平台时（见“pi”的“接入其他平台”）在该平台发放的 Key 名为“pi 接入”，列表中标“pi 接入”，没有复制、重命名和删除按钮（重命名和删除的命令也拒绝：“该 Key 由 pi 接入管理，请在 pi 网关页断开接入”），随接入的开关发放与删除。用这把 Key 的请求按 pi 的请求处理。

## 没有供应商时

六个网关的启用、停用和供应商操作都不以供应商的数量、是否选中或是否在队列中为前提：没有供应商、手动模式没有选中项、自动模式队列为空时都可以启用；运行中或停止时可以删除任何供应商（包括最后一家和正在使用的那家）、把最后一家移出队列、切换手动／自动。删除手动模式下选中的供应商后，选中项移到剩下的第一家处理普通请求的供应商（“仅特殊请求”的不算，见“压缩、辅助与网络搜索请求接管”），没有则为空。DSH 的 profile 里读不到可导入的供应商时同样可以接入。

网关运行而没有可用候选时，请求立即得到 503“没有可用供应商，请检查队列和熔断状态”，Codex 的 WebSocket 轮次以 1013 关闭，不排队、不进入无尽模式重试；添加供应商或加入队列后，新请求立即生效。停用、正常退出和启动恢复在没有可写回的供应商时还原启用前的连接并结束事务，各客户端的写回内容见对应小节。

端口被占用、客户端配置被外部修改、官方账号模式与网关互斥、Codex 已明确选择其他 provider 等与供应商无关的错误照常提示。

## Codex

Codex 底层保留两种连接方式，由已有配置和首次识别结果确定：

- **独立 Bearer Token**：沿用现有 `custom` 配置，只写 `base_url` 与 `experimental_bearer_token`，不修改 `auth.json`。`config.toml` 不存在、没有选择 provider，或选了 `custom` 但没有 `[model_providers.custom]` 时，启用网关会先补齐：在文件开头加 `model_provider = "custom"`，在文件末尾加 `[model_providers.custom]`（`name`、`wire_api = "responses"`），再写入地址和令牌；文件其余内容、注释和换行风格原样保留，停用后补上的字段不移除。已明确选择其他 provider（含当前 profile 的覆盖），或 `model_providers` 写成行内表时不补齐，仍提示在配置编辑器中处理。未补齐且网关未启用时，网关页按官方连接显示，不报错。
- **普通 API 登录**：使用 `auth.json` 的 `OPENAI_API_KEY`，仅修改该文件和当前选中供应商的 `base_url`。保留原有 provider 名称、profile、模型、协议、WebSocket 开关及其他 TOML 字节。

两种方式下，开启“接管模型列表”时另写顶层 `model_catalog_json` 一行和 `vela-models.json`。

首次启动只读识别已有连接并导入供应商；已使用本应用的安装保留原连接方式。普通 API 模式要求当前供应商已启用 `requires_openai_auth`，且凭据存储采用文件；若存在 Keyring、强制 ChatGPT 登录或独立认证配置覆盖，会提示原因，不自动清除它们或改写认证配置。连接方式界面入口已移除，原配置、自动识别和已保存值保留。

普通 API 网关运行期间，本地临时 Key 不会进入账号库；切换账号须先关闭网关。两文件写入有版本校验、回读和崩溃恢复，`auth.json` 的其他字段保留。

启用先绑定共享回环端口，再将两字段替换为本地地址和访问令牌。运行时切换供应商只更新内部路由，新请求生效，进行中的连接保持原供应商。关闭网关时选择供应商会直接写入其地址和 Key；配置里还没有 `custom` 连接时只保存选择，不写 `config.toml`，启用网关时才写入。**停用或正常退出写入当前供应商，不恢复启用前供应商**；自动模式使用最近成功响应的供应商，没有成功记录时使用队首；“仅特殊请求”的供应商不处理普通请求，不写回。没有可写回的供应商时（没有供应商、手动模式未选择、自动模式队列为空）还原启用前的连接：Bearer 模式还原 `custom` 原有的地址和令牌，启用前缺少其中一项时保留本地地址；普通 API 模式还原原 `base_url` 和 `OPENAI_API_KEY`，启用前没有 Key 时移除 `OPENAI_API_KEY` 和取值为 `apikey` 的 `auth_mode`。写入文件后需要重新打开 Codex，不自动重启客户端。

两字段受到外部修改时停止覆盖并保留事务记录；其他字段的外部编辑会保留。异常退出后，下次启动按同一事务完成写入。旧版已经解除接管的失效记录只清理元数据；仍由旧 provider 接管时提示处理，不执行旧版整份配置回滚。更换 Codex 目录前须先停用网关。

网关只转发发往供应商 `base_url` 的 API：未知路径、Responses、compact、models、搜索、图片和上传均使用同一原始载荷通道，包括 SSE 和 WebSocket。登录、插件和 MCP 的其他地址不经过网关。供应商地址在保存时按现有规则规范化，缺少版本段时补 `/v1`；转发保留部署子路径，本地 `/v1` 前缀替换为上游 base 路径。重定向原样返回。Bearer 认证替换为上游 Token，连接头按 HTTP 规范处理，模型和业务参数不重写。

网关按客户端原协议转发 HTTP、SSE 和原生 WebSocket，保留请求内容、流式载荷及必要的上游认证替换；不再提供供应商 WebSocket 能力勾选或 HTTP/SSE 桥接。WebSocket 首事件前断开等待重连、429 容量持续等待、上下文归属、逐轮并发与 RPM 保护继续有效，已输出后不重放。

Codex Responses WS 两端空闲 20 秒发送 Ping 保活，不延长生成超时。每轮首个业务事件输出前，明确容量、账号拒绝或模型不可用可在上下文和接管资格允许时换商，保持客户端连接并发送同一原始请求；暂时容量错误没有替代时释放并发并等待重试。首个业务事件输出后的错误保持原事件，不重放。

自动模式按线程归属和供应商优先级检查协议、模型、上下文、健康与容量并原子预占。换商始终经过安全重放检查；手动模式保持选中供应商。已有可靠归属的会话遇到暂时限流／容量不足时优先等待原供应商；新会话可尝试兼容候选。已输出业务内容或工具调用后禁止自动重放，响应游标固定原供应商，未知归属不跨供应商重放。已发送请求的首字节超时不能证明可安全重发。压缩接管、gzip／deflate／zstd 及暂存载荷的原有边界保持有效。

### 故障策略

“故障策略”和“高级设置”共用草稿、版本校验与“保存参数”。保存冲突保留两区输入，点击“重试”读取最新版本再提交。已有参数值保留；新增“额度／认证冷却 / 秒”默认 300 秒。

| 分类 | 处理 |
| --- | --- |
| RPM／RPS | 按请求窗口退避，只有明确请求限额进入 RPM 退避 |
| TPM／输入／输出 Token | 按对应 Token 窗口等待，不计作 RPM 限制 |
| 单次 Token／上下文／请求大小超限 | 返回原始原因，不缩减请求或盲重发 |
| 并发／连接数、突发／增长、短时消费速率 | 释放并发，退避后重新准入；短时消费不等于余额耗尽 |
| 明确容量不足（含部分 503／529，以及整句只有 `Service Unavailable` 的 429） | 对对应范围冷却；已有会话等待，新会话可换商，不计普通故障熔断 |
| 日／周／月等周期额度 | 本次跳过候选，有可靠重置时间则到期按需探测；无尽模式下按“限流重试”在原供应商重试 |
| 余额、消费硬上限、额度为零、401／明确认证失效或账号禁用 | 本次不重试原候选，安全换商或返回原因；无可靠恢复时间时冷却 300 秒 |
| 403 权限／地区／IP、模型不可用 | 按明确证据隔离模型或当前供应商；未知原因保留原文 |
| 未分类 429 | 在总预算内退避，不推断欠费或封禁 |
| 普通 5xx／明确服务错误、连接失败及可重试超时 | 有限重试与既有熔断阈值；已知会话优先原供应商短重试；连接失败在重发前先探测网络，网络不通时换商或暂存 |
| 参数、安全拒绝、端点／协议不支持、非暂时冲突及其他 4xx | 返回原因，不改请求、不以换商绕过安全拒绝 |
| HTTP 200 内嵌错误、SSE／WebSocket 错误帧 | 与 HTTP 错误共享分类、范围及结算，输出后不重放 |
| 本地限速、排队满、取消 | 本地等待或结束，不计上游故障 |
| 额度查询失败／查询接口 429 | 保留旧额度并退避查询，不据此判定推理服务故障 |

临时限流从“限流基础等待”（默认 5 秒）开始递增，本地上限为 60 秒或用户基础值中较大者，加入少量非负随机延迟。容量等待默认 60 秒。有效 `Retry-After`、相关维度重置及 Gemini `RetryInfo` 不得提前，超过一天也不截短；超过本次剩余预算就结束。恢复时间不明的额度／认证错误冷却后只允许一个新请求探测，成功解除、失败重新冷却；没有后台探测。

普通重试默认 3 次（加首次共 4 次），排队与重试等待预算默认 300 秒，只累计本地准入、容量、RPM 和重试间隔；上游执行期间不扣减该预算，每次发送独立使用完整首字节与静默时限。等待预算耗尽返回 `RETRY_BUDGET_EXHAUSTED`，上游首字超时仍为 `FIRST_BYTE_TIMEOUT`；临时限流和容量等待单独计轮次，仍受该预算、取消和停止约束。等待释放并发，每次真实发送都计 RPM。普通故障默认连续 4 次，恢复等待 60 秒、半开 2 次成功；普通 5xx 和连接失败使用独立连续阈值（默认 6）。额度、认证、限流、容量冷却与故障熔断分开，日志展示实际分类、范围、动作和等待时间。

Codex 已有归属时，普通服务故障及临时建连失败沿用原供应商 1、2 秒短重试（更长上游期限优先），共用普通次数与预算；TLS 握手失败按建连失败处理。已发送后的首字节超时和输出后断流不增加重放。首次有效输出后不再设总生成截止，仅保留流静默限制；WebSocket 每轮独立计时，心跳不延长预算。

“服务与网络故障”组的“断网探测与暂存”默认开启，各客户端分别保存；开启时显示“探测次数”（默认 3，可填 1–20）和“断网时静默”（默认 60 秒，可填 1–86400，见下文“响应静默时限”）。请求连接上游失败（连接失败、连接超时、TLS 握手失败、WebSocket 握手超时；网关回环不算），且接下来要重发到同一供应商，或已没有其他供应商可换时，先向该供应商本次失败的端点请求模型列表（`GET /v1/models`，带原凭据，单次 5 秒超时）。收到任何 HTTP 响应（含 401／404／5xx）即视为网络通，照原规则处理：按原有间隔重发，或在无处可换时返回失败。探测失败后隔 2 秒再试，连续失败达到“探测次数”视为网络不通：仍有其他可用供应商的请求不暂存，直接换商，不再做同商 1、2 秒短重试；无尽模式的请求和已无其他供应商可换的请求被暂存，等待列表显示“断网暂存”，不计等待与重试预算；在等待列表点“重发”会立即再试一次，网络仍不通时重新进入暂存；客户端断开或网关停止会结束暂存。自动模式下，暂存请求所等的供应商被移出队列时暂存随即结束，请求改按当前队列选路（见“移出队列后的在途请求”）。暂存期间后台每 5 秒探测一次，一旦收到响应立即重发到原供应商，不再等原重试间隔，这一轮也不计入普通重试次数。同一供应商同一端点上同时失败的请求共用一组探测。平台冻结优先于断网暂存：冻结期间不探测、不重发，暂存的请求留在原处；解冻后重新探测，网络通了才重发并提醒“网络已恢复”。

暂存只针对出问题的请求本身，不触发平台冻结，也不拦截该供应商的新请求；新请求照常发送，失败后各自走同一流程。进入暂存和恢复时各记一条日志（“网络不通，请求已暂存”“网络已恢复”）并各发一条系统通知。探测对象是出问题的供应商端点，因此“网络不通”也可能只是该供应商自身不可达；不回任何包的断网表现为请求卡在等待首字，最终按首字超时处理，不触发探测；专用搜索请求和 5xx 的同商重试不参与。普通模式下每次连接失败在探测前已计入熔断统计，供应商熔断后的请求按原规则处理。关闭开关后不探测、不暂存，连接失败按上文原有规则处理。

响应静默时限按响应所处阶段取值，每收到一批上游数据（保活也算）重新计时：

| 响应所处阶段 | 等待下一批上游数据的上限 |
| --- | --- |
| 等待响应头和第一批数据 | “首字节” |
| 响应已开始、还没有模型内容 | “流静默” |
| 流式响应已收到模型内容（仅 Claude） | “流静默”与“传输中静默”中较小的一个 |
| 响应已开始，且该供应商端点正处于断网暂存 | 再与“断网时静默”取较小的一个 |

“传输中静默”默认 300 秒（与“流静默”的默认值相同，要让输出途中的断流更早被发现可调小），“断网时静默”默认 60 秒，均可填 1–86400。模型内容指文字、思考或工具参数增量，只开出内容块不算。“断网时静默”从这一次等待数据开始时起算：端点处于或进入断网暂存时，最多等到“开始等待 + 断网时静默”，已超过就立即中断；暂存在到点前结束的，从结束那一刻起再等一个“断网时静默”；期间收到数据即回到一般时限。“首字节”和“流静默”超限沿用原有规则。“传输中静默”或“断网时静默”超限即丢弃本次尝试：尚未向客户端交付内容的请求，开启“完整响应后发送”或无尽模式时在原供应商重试（前者仍受普通重试次数与预算限制），重试前先探测网络，不通则转入断网暂存，客户端不会收到错误；其他尚未交付的请求照原有规则换商或返回错误；已交付部分输出的以 `STREAM_TIMEOUT` 错误帧结束。日志的超时阶段分别显示“传输中静默”“断网时静默”。压缩请求和 WebSocket 不使用这两个时限，非流式响应不使用“传输中静默”；“断网时静默”只在“断网探测与暂存”开启时生效。

请求最多 1 GiB，超过 2 MiB 使用权限受限的临时文件重放，完成或取消后清理。目标连接、TLS 和 HTTP 故障归对应供应商。调度层只维护当前路由、冷却和并发状态；启用用量记录时，由独立用量模块保存请求元数据、已报告 Token 和估算费用，不保存请求或响应正文。故障转移来源和改动见 [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md)。

## Claude Code

默认读取 `CLAUDE_CONFIG_DIR` 或 `~/.claude`；旧安装中的目录偏好继续兼容。首次从现有 `settings.json` 导入供应商，网关保持关闭。添加表单仅填写 `ANTHROPIC_BASE_URL`、`ANTHROPIC_AUTH_TOKEN`，地址一栏按 Claude Code 自己的写法显示（见下文“写回的地址与官方登录”）。`settings.json` 不存在或其中没有 `ANTHROPIC_BASE_URL` 且网关未启用时，网关页按官方连接显示，不报错，供应商照常添加、编辑和删除。

网关管理 `settings.json` 中 `env` 下的地址和 Token。接管期间同时将 `CLAUDE_CODE_GATEWAY_HINT_HEADERS` 设为 `"1"`、`CLAUDE_ENABLE_STREAM_WATCHDOG` 设为 `"0"`（避免客户端事件级看门狗在心跳持续 10 分钟后误断线，真断流由网关自身首字／静默时限与客户端字节级看门狗保护）；停用或恢复事务时仅当这两项仍等于受管值才还原原值（原先没有则移除），若用户已在外部改为其他值则保留外部修改，不报错拦截。首次导入和关闭状态下换商不修改这两项开关。缺少文件、env 或字段时补齐必要结构；其他字段、顺序、缩进和换行保留。无效 JSON、重复受管键或非字符串值停止操作。不会修改 shell 启动文件、环境变量、模型、权限和插件。检测到的其他认证来源仅提示，项目或组织的更高优先级配置仍由 Claude Code 决定。

Claude 使用共享根入口 `127.0.0.1:43721`，客户端继续追加原生 `/v1/messages` 等路径。请求路径按原有规则附加到供应商地址的部署子路径。HTTP、SSE、工具调用、原始载荷及 Anthropic 协议头保持，认证替换为对应供应商 Bearer Token。原生模型列表读取 `/v1/models` 并处理分页。参考 [Claude 配置](https://code.claude.com/docs/en/settings) 和 [环境变量](https://code.claude.com/docs/en/env-vars)。

Claude 每家供应商的添加／编辑弹窗提供“收到 message_stop 后立即结束响应”，新供应商默认关闭。每次转发采用实际选中供应商的值，自动换商后采用目标供应商的值。升级时旧全局值迁移给现有供应商，保存后移除旧字段。开启后，状态码低于 400、未压缩且未声明 `Content-Length` 的 SSE 响应，在 `message_stop` 交给客户端后立即结束并释放上游连接，不再等上游关闭；此后上游若还有数据不再读取。不满足条件的响应照常读到结束。提前结束的请求按成功记录用量，不标记上游 EOF。只作用于 Messages 协议，其他客户端不显示该开关。

Claude 压缩请求仅通过非空的原生 `x-claude-code-compaction` 请求头识别，执行期间显示压缩阶段并沿用压缩超时规则；正文中的压缩词语和压缩后的普通请求标记不会触发识别。启用接管提示头后需要重新打开 Claude Code。

每家 Claude 供应商另有三个默认关闭的开关：

- **过滤 Token 计数请求**：在本地以标准 404 不支持响应处理 `/v1/messages/count_tokens`，不访问上游、不记用量或供应商故障；不返回虚构 Token 数。
- **完整响应后发送**：六个客户端的供应商都有，规则见下文“完整响应后发送”。
- **无尽模式**：固定本次选中的供应商持续重试，不把暂时性失败返回客户端；Codex、DSH 与 pi 供应商也有同一开关，规则见下文“无尽模式”。

同一表单另有“处理普通请求”和“接管压缩请求”“接管辅助请求”“接管网络搜索请求”三个接管开关，Codex 供应商同样提供，规则见下文“压缩、辅助与网络搜索请求接管”。

完整响应或无尽模式下，流式 Messages 等待期间每 5 秒发送 SSE `ping`；最终失败按编码解压并提取真实上游错误类型与消息，经标准 SSE `event: error` 返回；非流式拒绝按真实错误类型映射对应 HTTP 状态码（如 400／401／403／404），异常日志保留上游实际状态。

### 完整响应后发送

Codex、Claude Code、Grok Build、DSH、Antigravity 和 pi 的供应商添加／编辑弹窗都有“完整响应后发送”，默认关闭，按供应商保存。开启后，网关把该供应商的响应收完整再交给客户端，客户端不会拿到半截输出：

- **适用的请求**：Messages（`/v1/messages`）、Responses（`/v1/responses`，含 Codex 的 WebSocket）、Chat Completions（`/v1/chat/completions`）和 Gemini 的 `generateContent`、带 `alt=sse` 的 `streamGenerateContent`。压缩（`/responses/compact`）、Token 计数、模型列表和 Gemini 不带 `alt=sse` 的 JSON 数组流照常转发，不缓冲。
- **什么算完整**：协议自己的结束已收到，且编码与传输完整。Messages 为 `message_stop`；Responses 为 `response.completed`，以及供应商自己声明的 `response.incomplete`（如达到输出上限）；Chat Completions 为全部 choice 给出 `finish_reason`（含 `length`）；Gemini 为全部候选给出 `finishReason`。供应商声明被截断或被过滤的响应按原样交付。没有结束标记、解码失败、连接中断或超时的响应整份丢弃。
- **丢弃之后**：向同一家供应商重新请求，沿用普通的重试次数与重试预算；同时开启无尽模式时不限次数。该供应商在重发前被移出队列时，改按当前队列选路（见“移出队列后的在途请求”）。响应里带着明确错误（如 `response.failed`、`error` 事件）时，暂时性错误同样重试，其余直接返回错误，不附带已收到的部分输出。
- **等待期间**：流式请求先返回 200 并每 5 秒发送一次保活，保活用各协议里客户端会忽略的内容：Messages 是 `ping` 事件，Codex 的 Responses 是 `response.in_progress` 事件（Codex 只把事件算作活动，SSE 注释行和 WebSocket Ping 都不算），其余是 SSE 注释行。上游开始输出后，快捷面板显示“传输中／缓冲响应”。
- **最终失败**：已经开始的流用该协议自己的错误格式结束——Messages 的 `event: error`、Responses 的 `response.failed`（带 `error.code` 与 `error.message`）、Chat Completions 的 `{"error":{…}}`、Gemini 的 `{"error":{"code","message","status"}}`；非流式请求返回对应的 HTTP 状态码。
- **Codex WebSocket**：一轮的全部帧暂存到 `response.completed` 等结束事件才一次交给客户端；交付前上游断开或静默超时，按“WebSocket 重连”的间隔和次数重连并重发本轮，客户端只看到完整的那一次。带明确错误结束的一轮只交付错误帧。WebSocket 不支持无尽模式。
- **缓存位置**：前 2 MiB 在内存，超出部分写入网关私有临时目录，上限 1 GiB，交付或丢弃后删除。
- 已有的“收到 message_stop 后立即结束响应”仍只对未压缩、未声明长度的 Messages 流生效；“传输中静默”仍只用于 Claude。

“模型映射”把请求模型改写为该供应商实际使用的上游模型，在“编辑 API”弹窗的“模型映射”分页设置，只有 Claude 供应商提供（DSH 的 Flash／Pro 映射见“DSH 模型映射”）。分页固定列出 Fable、Opus、Sonnet、Haiku 四行系列，每行为该系列选一个上游模型：从该供应商的模型目录选择，或选“手动填写…”自行输入，选“不映射”则该系列按原名转发；每行下方列出近 7 天 Claude Code 实际请求过的该系列模型 ID 及次数，没有时显示“近 7 天未请求”。系列按请求模型判断：别名（`fable`、`opus`、`sonnet`、`haiku`，`opusplan` 归 Opus）或带系列名的 Claude 模型 ID，可带供应商前缀和 `[1m]` 后缀；其余模型不属于任何系列。折叠的“按模型 ID 单独指定”逐条填写“请求模型 → 上游模型”，请求模型输入时提示网关模型列表、该供应商目录和近期请求过的模型，单独指定的模型优先于所属系列的映射。模型 ID 均为完整 ID，区分大小写，不支持通配符；单独指定的请求模型只能出现一次且不能映射到自身，系列与单独指定合计最多 512 条；全部设为不映射并删除单独指定后保存即清除。“刷新模型列表”重新读取目录。命中时只改写发往该供应商的请求体 `model`，换商后按目标供应商自己的映射处理，未映射的模型按原名转发；响应里的 `model` 不改写。白名单和路由仍以请求模型判断，用量记录上游模型。改写要求请求体是有效 JSON，否则返回 400。保存映射不改变供应商版本，已有线程归属保持。

Codex 与 Claude 启停及换商使用相同事务：先监听再接管，热切换不写配置，停用或退出写回当前供应商；自动模式写回最近成功供应商、无成功记录则队首；没有可写回的供应商时还原启用前的连接，Claude 启用前没有的地址或 Token 字段从 `env` 中移除。Claude 写回的地址用 Claude Code 的写法，打开“官方登录”后不写回供应商，见下文“写回的地址与官方登录”。文件变更提示重新打开对应客户端。三个本地网关地址均禁止作为上游。

“编辑 API”弹窗的“端点”分页可以添加辅助 `base_url`，也可将任一辅助地址一键设为主地址，原主地址保留为辅助地址。网关默认每五分钟比较连接响应延迟，新连接优先使用较快的可达地址；间隔在高级设置调整。已绑定线程、响应游标和重连保留实际端点，测速不调用模型或占用业务 RPM。主副地址必须属于同一供应商、使用同一 Key；网关关闭时仍恢复当前保存的主地址。新线程首次绑定必须先保存归属；保存失败只拒绝该绑定，重试仍保留原候选。已有归属的定时刷新保存失败会保留旧端点并记录普通诊断，不阻断已有归属的请求。

### 写回的地址与官方登录

Vela 往 `settings.json` 写供应商地址时（停用、退出、启动恢复，以及网关关闭时选择供应商），写的是 Claude Code 自己的写法：去掉结尾的 `/v1`，由 Claude Code 自己接上 `/v1/messages`。供应商保存的地址、“端点”分页和连接测试仍是带 `/v1` 的上游地址；供应商表单的 `ANTHROPIC_BASE_URL` 一栏显示 Claude Code 的写法。

- 只去掉结尾的那一段 `/v1`：`https://api.example.invalid/v1` 写成 `https://api.example.invalid`，`https://api.example.invalid/anthropic/v1` 写成 `https://api.example.invalid/anthropic`。
- 版本段在路径中间（`/v1/proxy`、`/v2/site/v1`）、Vertex AI 地址，或结尾不是 `/v1`（`/v1beta`、`/v4`）的地址原样写回。这类地址无法用 `ANTHROPIC_BASE_URL` 表达，Claude Code 直连时请求不会落在原来的上游路径上，只能经网关使用。
- 网关页的“当前连接”把 `settings.json` 里的地址和供应商地址按同一规则规范化后再比较，两种写法都认得出是哪一家。
- 升级：旧版在停用状态下留在 `settings.json` 里的带 `/v1` 的地址不会自动改写，重新选择一次该供应商，或启用再停用网关即可；启动恢复两种写法都接受，不把旧写法当成外部修改。

Claude 网关页“启用”所在的一组按钮里有“官方登录”（默认关闭；只有 Claude 有，快捷面板没有，所选实例早于 v0.65.0 时不显示）。它决定网关不接管期间 `settings.json` 里留什么：关闭时照上文写回所选供应商，Claude Code 直连该供应商；打开后不写供应商的地址和 Token，Claude Code 使用它自己的官方登录。Vela 仍不代办登录、不续期令牌、不改动登录凭据，这个开关只涉及 `ANTHROPIC_BASE_URL` 和 `ANTHROPIC_AUTH_TOKEN` 两个键，保存在 `gateway.json` 的 `officialLogin`。

| 状态 | 操作 | `settings.json` |
| --- | --- | --- |
| 未接管 | 打开开关 | 现有的地址和 Token 是 Vela 认得的才移除这两个键；其他值拒绝并保留 |
| 未接管 | 关闭开关 | 写入所选供应商（Claude Code 写法的地址） |
| 未接管，开关已打开 | 选择供应商 | 不改文件，只记下选择 |
| 接管中 | 切换开关 | 不改文件，只改变停用时写什么 |
| 接管中，开关已打开 | 停用、退出、改为“仅为 pi 开启” | 移除这两个键，提示头与流看门狗照旧还原 |
| 接管中，开关已打开 | 自动模式有新的成功供应商 | 不更新写回目标 |

- **认得的值**：没有地址；本机网关地址加本机 Key；任何一家供应商的地址加它的 Token（两种写法都算）。其他情况（供应商的地址配了别的 Token、有地址而没有 Token、不属于任何供应商的地址）一律拒绝并保留原样，提示“settings.json 里的连接地址不属于 Vela 的供应商，已保留；请先移除后再开启官方登录”。只有 Token 而没有地址的是你自己的设置，不动；`settings.json` 不存在时不创建。接管中打开开关后停用也一样：启用前文件里只有 Token、没有地址的，停用时把这个 Token 原样放回。
- **关闭时写入谁**：与停用相同，手动模式为选中的供应商，自动模式为最近成功的、没有则队首；没有可写回的供应商时不改文件。文件里原有的地址不论来源都会被覆盖。
- **“仅为 pi 开启”期间**网关没有接管 `settings.json`，按“未接管”处理。
- **提示**：未接管时打开提示“已改用官方登录，请重新打开 Claude Code”，关闭提示“已改为直连所选供应商，请重新打开 Claude Code”（没有供应商时为“官方登录已关闭”）；接管中分别提示“官方登录已开启，停用网关后生效”“官方登录已关闭，停用网关后直连所选供应商”。开关打开、网关未启用时选择供应商提示“已选择供应商，启用网关后生效”；停用时提示“已改回官方登录，请重新打开 Claude Code”。
- **未生效提示**：开关打开、网关未启用，而 `settings.json` 里仍有连接地址（例如外部写入的）时，按钮右侧显示“settings.json 仍有连接地址，官方登录未生效”。
- 账号页的 Claude 账号列表在网关接管中按开关显示不同的提示，见[账号与客户端配置](clients.md)。

### Vertex AI Key

Claude 与 Antigravity 供应商的 API 表单有“接入方式”，可选“普通端点”或“Vertex AI”。选 Vertex AI 后选择“区域”（列表之外的选“自定义…”填写）并填“项目 ID”，地址随之自动组出、不可手改，凭据一栏为 Google API Key；项目 ID 留空时使用不分区域的 express 端点 `https://aiplatform.googleapis.com/v1/publishers/<发布方>`。已保存的地址符合这一格式时，打开表单即显示为 Vertex AI。

Claude 供应商的 `ANTHROPIC_BASE_URL` 以 `/publishers/anthropic` 结尾时（如 `https://aiplatform.googleapis.com/v1/projects/<项目>/locations/<区域>/publishers/anthropic`），按 Claude on Vertex AI 转发，Token 为 Google API Key。网关把 `/v1/messages` 改发到 `…/models/<模型>:rawPredict`（请求体 `stream` 为 `true` 时用 `:streamRawPredict`），`/v1/messages/count_tokens` 改发到 `…/models/count-tokens:rawPredict`；请求体去掉 `model`（计数请求保留）、没有 `anthropic_version` 时补 `vertex-2023-10-16`；认证改用 `x-goog-api-key`，不再发送 `Authorization`、`x-api-key` 与 `anthropic-version` 头，多个 `anthropic-beta` 合并成一个；地址上的查询参数（如 `?beta=true`）不带到上游。模型 ID 结尾的 `-YYYYMMDD` 改写为 `@YYYYMMDD`，先套用模型映射再改写；其他写法不同的模型（如 `claude-3-5-sonnet-v2@20241022`）用模型映射指定。Vertex AI 只有 Messages 接口：其他路径不发往这类供应商，也没有模型列表接口，模型需在白名单填写。连接测试与指纹检测按同样方式发送。Google 的文档只写明 OAuth／ADC 可用于 Claude，API Key 是否可用取决于项目设置；这一路径未对真实服务验证。

## Antigravity

Antigravity 网关只接管终端里的 Antigravity CLI（`agy`）；Antigravity app 继续使用它自己的 OAuth 账号直连，不经过网关。供应商使用 Gemini 原生协议：`base_url` 填 Gemini API 地址（如 `https://generativelanguage.googleapis.com`）加 API Key，或在“接入方式”选 Vertex AI（地址组到 `…/publishers/google` 为止，见上文“Vertex AI Key”）加 Vertex AI Key。上游认证一律使用 `x-goog-api-key`。供应商只能手动添加或通过供应商链接导入，没有“导入当前配置”。接管开关只有“接管网络搜索请求”（新供应商默认勾选），压缩与辅助请求接管不适用于 Antigravity。

启用网关时，Vela 把连接信息写入私有文件 `~/.vela/antigravity/agy.env`（权限 0600，含 `AGY_LLM_GATEWAY_URL`、`AGY_LLM_GATEWAY_API_KEY`、`AGY_LLM_GATEWAY_WIRE_PROTOCOL=genai`），并在 shell 启动文件里写入一段固定的 `agy` 函数，位于 `# >>> vela agy >>>` 与 `# <<< vela agy <<<` 之间。函数只在该文件存在时把这三个变量交给 `agy`，文件不存在时原样运行 `agy`；令牌和地址不出现在启动文件里。`agy remote-control` 及 `--remote-control` 参数使用 Google 登录，始终不经过网关。

- 写入位置：登录 shell 的启动文件不存在时新建；zsh 为 `~/.zshrc`（`ZDOTDIR` 在主目录内时取其中的 `.zshrc`），bash 在 macOS 为第一个存在的 `~/.bash_profile`／`~/.bash_login`／`~/.profile`、其他系统为 `~/.bashrc`，fish 为 `~/.config/fish/config.fish`；非登录 shell 的启动文件只在已存在时写入。Windows 只写已存在的 PowerShell 配置文件。符号链接写到其目标；无法按文本读取的文件不改动并报告。
- 生效时机：启用后需打开新的终端；已在运行的 `agy` 不受影响。退出 Vela 时只删除 `agy.env`，函数保留，下次启动按原状态恢复；手动停用网关时删除 `agy.env` 并移除函数块。Vela 异常退出留下的 `agy.env` 在下次启动时清除，此前新开的 `agy` 会连到已停止的网关而报错。
- 网关页在客户端切换右侧显示函数写入了哪些文件；悬浮提示给出可在其他 shell 手动使用的命令。
- `agy` 把选过的模型按显示名称保存在 `~/.gemini/antigravity-cli/settings.json` 的 `model` 里；模型列表里找不到这个名称时，它不报错，直接改用列表第一个。网关运行期间，Vela 只读这一项并与当前已知的模型列表比对，对不上时在同一位置提示“agy 已保存的模型“…”可能不在网关模型列表中，agy 会改用“…””；文件不存在、没有保存模型或尚无已知模型时不提示。Vela 不修改该文件，也不为这条提示查询供应商。比对不分大小写：名称与列表中某个模型的 ID 或显示名称相同，或按 ID 的写法折算（空格换成 `-`、去掉括号，如 `Gemini 4 Carbon (High)` 折算为 `gemini-4-carbon-high`）后与某个 ID 相同，即视为在列表中；`agy` 自带名称与模型 ID 写法不一致的模型可能被误提示。
- 模型列表由 Vela 在本地回答，`/v1beta/models`、`/v1/models` 与 `/models` 都按 Gemini 的形式返回：白名单与“模型列表”中的模型合并后返回，`agy` 启动时使用第一个；在“高级 → 模型列表”点“设为默认”把某个模型排到最前，再点一次取消。尚无任何已知模型时，Vela 先向队列中没有白名单、也没有可用模型列表的供应商查询（多个供应商同时查询，每个上限 10 秒，整体不超过 12 秒），结果与手动“刷新模型列表”一样保存，再用查到的模型在本地回答；仍然没有模型时返回 503，并说明第一个查询失败的供应商及原因，不再透传供应商自己的列表。队列中没有供应商时不做查询，这一请求按普通请求处理（没有可路由的供应商时返回“没有可用供应商”）。Vertex AI 没有模型列表接口，需在白名单填写模型 ID。
- Vela 自己读取供应商的模型列表（供应商的“刷新模型列表”和供应商测试的“重新拉取模型”）时先请求 Gemini 的 `/v1beta/models`；供应商对它返回 404 时，改为请求同一地址下 OpenAI 形式的 `/v1/models`（地址填到 `/v1beta` 的也是去掉版本后再拼），并改用 `Authorization: Bearer` 携带 Key。有些中转站用 Gemini 协议提供模型，却只在 `/v1/models` 列出模型。这种列表是中转站的全部模型，也不说明各自支持的协议，所以只保留名称含 `gemini` 的；名称不含 `gemini` 但确实能用 Gemini 协议调用的模型请在白名单或“模型列表”手动填写。尚无任何已知模型时由 `agy` 的列表请求触发的查询（见上一条）也按这一顺序进行，这类供应商不必先手动刷新。
- `agy` 请求里的计费标签 `labels` 只有 Vertex AI 接受，发往 Gemini API 地址时去掉，其余内容原样转发。`agy` 的遥测上报由网关直接应答，不转发。
- 思考强度：`agy` 把思考档位当作模型目录里的独立条目（如 `gemini-4-carbon-high`，显示为 `Gemini 4 Carbon (High)`），发请求时把地址换回基础模型，并在 `generationConfig.thinkingConfig.thinkingLevel` 写明档位；Vela 原样转发，不增删。模型列表因此在 `agy` 这样处理的模型后面紧跟各档位条目：`gemini-4-carbon`、`gemini-4-argon`、`gemini-3.8-flash` 为 Low／Medium／High，`gemini-4-hydrogen`、`gemini-4-neon` 另有 XHigh（`agy` 1.5.25 逐档实测）。基础模型本身仍排在前面，`agy` 启动时用的仍是列表第一个；已保存的带档位模型（如 `Gemini 4 Carbon (High)`）经网关可直接使用，选中带档位的条目时 `/effort` 显示该档位，选中基础模型时仍显示不可调。档位条目只出现在回答 `agy` 的列表里，名称用 `agy` 自己的写法，列表里已有同名模型时不重复；请求仍以基础模型到达网关，白名单、路由与用量都按基础模型处理。其他模型的带档位名称会被 `agy` 原样发给上游，所以不列档位，需要时用 `agy --effort <档位>` 启动。按 `agy` 的更新日志，1.5.7 起才在经网关时去掉档位后缀，更早的版本请先升级再选用档位条目。
- 连接测试默认模型为 `gemini-2.5-flash`；指纹检测不支持 Antigravity。用量记在客户端 Antigravity 下，来源为网关。

## Grok Build

默认读取 `GROK_HOME` 或 `~/.grok` 下的 `config.toml`，本地入口为 `127.0.0.1:43721/v1`。供应商表单选择 `responses`、`chat_completions` 或 `messages`，只向协议匹配的供应商转发；模型和原始内容保持不变。识别完整自定义模型、内置模型局部覆盖、共享供应商、全局端点和显式环境变量，分别处理模型的 `base_url` 与 API 认证地址 `api_base_url`。未知协议或认证方式保留为未识别，不猜测。

首次发现只读展示。在“导入并接入”中一次预览并读取当前有效配置、模型、协议、地址来源、`endpoint.env` 简单赋值及凭据可用性；文件不会被执行，不支持命令替换或变量展开。确认后，将明确识别的当前 API 连接和已有模型参数迁入 `vela` 模型项并直接接入；已接入时展示现有供应商，不要求停用或重复导入。当前连接与已有供应商的地址和凭据相同时复用那一家；那一家是“仅特殊请求”的供应商（例如先用“DeepSeek Key”添加的）时不复用，另建一家处理普通请求的供应商并选中它，原来那家不动。其他配置、注释、MCP 和工具设置保留。配置、环境文件与私有供应商库采用版本检查，写入失败时还原已写入的文件；歧义或缺失字段才要求补选，来源细节收进折叠区。

导入后，在 Grok 中选择 `vela` 使用 API，选择官方模型使用 `grok login` 管理的登录。启停网关仅调整受管 API 模型连接；运行中选择或把供应商改为另一种 API 协议需先停用网关（删除供应商、移出队列或切换模式不受此限制；因此落到另一种协议的供应商时，请求返回 503，停用再启用后恢复），配置页可编辑 TOML 原文。供应商不支持额度查询时显示不可用。

旧终端已继承的变量不会随环境文件迁移而消失。导入完成后按弹窗给出的 `unset` 变量列表清除当前终端变量，或重新打开终端，再运行 `grok login` 并选择官方模型。官方 OAuth 凭据由 Grok 登录和刷新，不导入供应商队列，也不自动执行外部认证命令。模型自身的 API 凭据优先于全局登录偏好，因此官方登录和 API 模型可以分别使用。

Grok 使用普通请求准入，不套用新线程／压缩接管开关；API 协议为 `responses` 的供应商可以开启“接管网络搜索请求”，规则见下文“压缩、辅助与网络搜索请求接管”。容量型错误先尝试合格替代，没有替代时释放并发并等待有效重试限制，取消和停止会退出等待。

## pi

pi 网关只管 pi `models.json` 里 `providers.vela` 节点和接入其他平台时的 `vela-codex` 等五个节点（见“接入其他平台”），以及勾选时 `settings.json` 的默认模型；pi 的其他 provider 与 OAuth 订阅照常直连，不经过网关。pi 没有“当前 provider”，启用网关不改变 pi 正在用的模型，用户在 `/model` 里选 `vela/<模型>`（或 `vela-codex/<模型>` 等）才经过网关。pi 的目录、账号与配置页见[账号与客户端配置](clients.md)的“pi”。

### 节点

启用即写入节点，不必先添加或导入供应商（没有供应商时节点的模型清单为空）；pi 发现文件变化后自行重新读取，不必重启，网关页提示“已接入，在 pi 的 /model 选择 vela 模型”。节点名为 `Vela`，`apiKey` 是本机网关令牌，另写 `compat.sendSessionAffinityHeaders: true`，让 pi 在请求里带上会话标识（见下文“新线程”）。每个模型带自己的 `api` 与 `baseUrl`，同一个节点因此可以同时有四种协议的模型：

| 协议 | `api` | `baseUrl` |
| --- | --- | --- |
| Responses | `openai-responses` | `http://127.0.0.1:<端口>/v1` |
| Chat Completions | `openai-completions` | `http://127.0.0.1:<端口>/v1` |
| Messages | `anthropic-messages` | `http://127.0.0.1:<端口>` |
| Gemini | `google-generative-ai` | `http://127.0.0.1:<端口>/v1beta` |

pi 把 Key 里的 `$NAME`、`${NAME}` 读作环境变量、以 `!` 开头的读作命令，所以写入令牌时 `$` 写成 `$$`、开头的 `!` 写成 `$!`，pi 读回的仍是原令牌。`models.json` 的其余内容（用户的 provider、`//` 注释、尾逗号、缩进）按原字节保留；文件原本不存在时由网关创建，停用后只剩空的 `providers` 时一并删除。

模型清单与其他客户端的本地模型列表相同：自动模式取已入队供应商、手动模式取选中供应商的模型并集（白名单或有效模型目录），再加上“模型列表”的手动项。一个模型有多家供应商时用列表中第一家的协议；只手填的模型用第一家允许它的供应商的协议，没有供应商允许时不写入。每个模型另写 `contextWindow`、`maxTokens`、`reasoning` 和 `input`（是否含 `image`），取自 models.dev 与“模型列表”的手动值；models.dev 给齐输入、输出、缓存读、缓存写四项价格时写 `cost`。“模型列表”每行的“编辑参数”对 pi 另有“输出上限”“图片输入”两项。网关运行期间，队列、模式、白名单或模型列表变化后节点随之重写。

网关页的 pi 接入区显示本机 pi 的版本（`pi <版本>`，找不到时后台每分钟最多再找一次）和节点状态：

- **节点被外部修改**：节点已不是网关上次写入的内容。网关不再覆盖它，停用时也不移除；点“重新写入”并确认后用网关当前的模型覆盖。只覆盖确认框列出的节点（和 `web-search.json`），并核对 `models.json`、`web-search.json` 仍是确认时读到的版本；确认期间又有别的节点或搜索配置被外部修改，或确认的文件又被改过时，提示“pi 的配置文件在确认期间又被外部修改，请重新确认”，页面刷新后重新确认，这次不写入。
- **已有同名 vela 节点**：启用前 `models.json` 里已有不是 Vela 写入的 `vela` 节点，启用被拒绝：“pi 的 models.json 已有不是 Vela 写入的 vela 节点，请改名或删除后再启用”。
- **有同名 vela 登录**：pi 的 `auth.json` 里有名为 `vela` 的登录时，pi 会用它代替节点里的令牌。启用前遇到即拒绝（“pi 的 auth.json 已有名为 vela 的登录，pi 会用它代替网关的 Key；请先在 pi 中退出该登录”），运行中出现时提示。
- **含区块注释**：pi 1.9.0 读 `models.json` 时不认识 `/* */`，会忽略整份文件；网关照常写入并提示“pi 可能读不出”。

勾选“设为 pi 默认模型”并选一个模型后，网关在 pi 的 `settings.json.lock` 下把 `defaultProvider` 写成模型所在的节点（`vela`，或接入节点如 `vela-codex`）、`defaultModel` 写成该模型；`enabledModels` 是非空列表且不包含它时追加 `<节点>/*`，之后换到另一个节点的模型时移除先前追加的那一项。下拉框里 `vela` 节点的模型只显示模型名，接入节点的显示为 `vela-codex/<模型>`，两个节点有同名模型时按所选的节点写入；`vela` 节点的模型 ID 本身含 `/`、显示得与接入节点的某个模型相同时（如 `vela-codex/m` 与 `vela-codex` 节点的 `m`），两项都显示完整的节点名（`vela/vela-codex/m`、`vela-codex/m`）。取消勾选或停用网关时，只把仍是网关写入值的键还原为写入前的值；用户在 pi 里改过默认模型的显示“默认模型已被外部修改”，不再覆盖也不还原。

停用网关（含正常退出）时移除全部节点并还原默认模型，节点或默认模型被外部改过的保留原样并提示，网关照常停止；正常退出保留启用意图和各平台的接入，下次启动重新写入。两个文件的写入有版本校验和中断恢复，几个节点的改动合并成每个文件一次写入；网关只记录写入的节点、默认模型及其原值，不保存文件全文。

### 接入其他平台

网关页的“接入其他平台”折叠区为 Codex、Claude Code、Antigravity、Grok Build、DSH 各列一个开关（服务器版没有 Antigravity，命令也拒绝）。打开后 pi 可以在 `/model` 里直接选用该平台网关的模型：请求经该平台的网关转发，进入它的供应商队列，并发、RPM、熔断、额度、无尽模式与接管规则都按该平台的设置生效。所选实例早于 v0.60.0 时没有这一区。

- **打开**：在目标平台的网关发放一把访问 Key，名称为“pi 接入”（与已有 Key 重名时为“pi 接入 2”等），再记下接入；pi 网关运行中时立即在 `models.json` 写入节点，否则等 pi 网关启用时写入。节点写入失败（如下文的同名节点或登录）时撤回接入并删除刚发放的 Key。每次接入都发放一把新的 Key，ID 为 `pi-link-<平台>-<UUID>`：断开后马上重新接入，持旧 Key 的连接也不会重新放行。
- **关闭**：先从 `models.json` 移除节点，再删除 Key。删除 Key 失败时提示“已断开接入，但未能删除 X 网关中的 pi 接入 Key：…；将在 pi 网关下次启停时重试”，Key 暂时留在该平台的列表上。
- **节点**：名为 `vela-codex`、`vela-claude`、`vela-agy`、`vela-grok`、`vela-dsh`，显示名为“Vela (<平台名>)”，`apiKey` 是该平台的“pi 接入”Key（写法同上文的转义；配置页只显示占位文字，见[账号与客户端配置](clients.md)），同样写 `compat.sendSessionAffinityHeaders: true`。模型清单与参数取该平台自己的本地模型列表，规则同上文；pi 网关运行期间，该平台的队列、模式、白名单或模型列表变化后节点随之重写。各平台的协议与地址：

| 平台 | `api` | `baseUrl` |
| --- | --- | --- |
| Codex | `openai-responses` | `http://127.0.0.1:<端口>/v1` |
| Claude Code | `anthropic-messages` | `http://127.0.0.1:<端口>` |
| Antigravity | `google-generative-ai` | `http://127.0.0.1:<端口>/v1beta` |
| Grok Build | 按每个模型第一家供应商的协议，同上文的四种 | 同上文 |
| DSH | `openai-completions` | `http://127.0.0.1:<端口>/v1` |

  DSH 节点只列 Flash 与 Pro 两个官方模型 ID，并另写 DeepSeek 所需的 `compat`（`maxTokensField: "max_tokens"`、`thinkingFormat: "deepseek"`、`requiresReasoningContentOnAssistantMessages: true`、`supportsStore: false`、`supportsDeveloperRole: false`）。
- **状态**：每行显示节点里的模型数，以及：目标平台网关未启用时“<平台> 网关未启用，请求会被拒绝，pi 不会重试”；Key 在别处被删除时“接入 Key 已被删除，将在 pi 网关下次启停时重新发放”；节点被外部修改、已有同名节点、`auth.json` 有同名登录，含义与 `vela` 节点相同。只有出问题的那个节点停写，其他节点照常；运行中打开接入遇到同名节点或登录时拒绝，提示同 `vela` 节点（节点名换成 `vela-codex` 等）。“重新写入”一次覆盖确认框列出的所有被外部修改的节点。
- **请求**：网关凭“pi 接入”Key 认出 pi 的请求，按 pi 的方式处理：网关自己的错误按 pi 请求的协议成形并带 `out of budget: `／`insufficient_quota: ` 前缀（目标平台网关已停用时返回 503“网关已停止”，pi 不会重试）；目标平台的供应商开启无尽模式时，四种协议的流式请求都提前开流，保活与开流后的错误同上文“请求”；“新线程”按 pi 的会话标识与协议识别对话（见“新线程”），“压缩后接管”不适用。请求的用量记在目标平台这把 Key 名下。
- **客户端身份**：发往上游的请求换成目标平台客户端的身份，与该平台的“连接测试”用同一份记录（见[客户端](clients.md)的“供应商测试与检测”）：Codex 用网关记下的 User-Agent 与 originator，加上当前 Codex 目录的 installation_id（`x-codex-installation-id` 标头；不超过 2 MiB 的 Responses 请求在 `client_metadata` 中也补上，更大的请求按原样流式转发），pi 请求没带 `thread-id` 时用 pi 自己的会话标识；Claude Code、Grok Build、DSH、Antigravity 只换 User-Agent。只改发往上游的那份请求，提示词、`prompt_cache_key`、Vela 的会话识别与用量归属都不变。目标平台还没有记下完整身份（从未经网关正常用过该平台，或 Codex 目录读不到有效的 installation_id）时，按 pi 自己的身份原样转发，接入行提示“尚未记录 <平台> 的客户端身份”；正常启用该平台网关（不是“仅为 pi 开启”）并用该平台客户端完成一次请求后生效。
- **默认模型**：接入节点的模型也可设为 pi 默认模型（见上文）；断开默认模型所在的接入时，默认模型一并还原。
- **补偿**：Vela 启动、pi 网关启用和停用时，核对接入与各平台的“pi 接入”Key：接入的 Key 不在了就重新发放并改写节点，没有对应接入的“pi 接入”Key 删除；恢复中断的写入时，引用已删除 Key 的节点不再写回。

要求 Claude Code 完整请求特征（system 提示、`x-app`、`metadata.user_id` 等）的上游，以及上游的版本区间、黑名单等额外限制，仍可能拒绝经接入转来的 pi 请求；目标平台的网关停用期间，pi 在该节点上的请求都会失败。

### pi 网络搜索走 Vela

装有 pi 的网络搜索扩展 pi-web-access（pi 目录的 `npm/node_modules/pi-web-access`，或 `settings.json` 的 `packages` 列出它）时，“接入其他平台”区在各平台之后多一个开关“pi 网络搜索走 Vela”；没装时不显示，所选实例早于 v0.60.0 时也没有。打开后，pi-web-access 的搜索改走已接入平台的网关，由各家官方原生搜索回答。按 pi-web-access 0.48.0 的设置项写入 `web-search.json`：

| 已接入的平台 | 搜索源 | 写入的键 |
| --- | --- | --- |
| DSH | `deepseek` | `deepseekBaseUrl`（`http://127.0.0.1:<端口>`，不带 `/v1`，扩展自己拼接口路径）、`deepseekApiKey` |
| Codex | `openai` | `openaiResponsesUrl`（`http://127.0.0.1:<端口>/v1/responses`）、`openaiApiKey`、`openaiSearchModel`、`openaiSearchProviders: []` |
| Grok Build | `xai` | `xaiResponsesUrl`（同上）、`xaiApiKey`、`xaiSearchModel`、`xaiSearchTools: ["web_search", "x_search"]` |
| Antigravity | `gemini` | `geminiBaseUrl`（`http://127.0.0.1:<端口>`，扩展自己加 `/v1beta`）、`geminiApiKey`、`searchModel` |

- **Key**：各平台为 pi 接入发放的访问 Key；以 `$` 或 `!` 开头时前面多写一个 `$`，pi-web-access 读回原值。`openaiSearchProviders` 写成空列表，否则 pi-web-access 会先用 pi 已登录的 `openai-codex`／`openai` 搜索，不经 Vela。
- **路由**：`searchRouting.providers` 按 deepseek、openai、xai、gemini 的顺序排在用户原有的搜索源之前，同名的只留一个；`fallbackOn` 含 `transient`、`quota`、`network`、`empty`、`invalid-response`、`unsupported`，再接用户原有的类别。网关上的模型不会原生搜索时，回答里没有搜索调用（`invalid-response`）或报不支持（`unsupported`），搜索换下一个来源。`useCurrentModel` 写成 `false`，不用 pi 当前的模型和登录搜索。`searchProvider`／`provider` 会让 pi-web-access 忽略 `searchRouting`，开关打开期间暂时移除，还原时放回；`timeoutMs` 等其他字段保留。
- **搜索模型**：开关打开后每个搜索源一行，标出经哪个平台、是否已写入。需要模型的各有一个下拉，只列该平台接入节点里协议相符的模型（OpenAI、xAI 为 Responses，Gemini 为 Gemini Native；Grok Build 的其他协议模型不列），默认第一个，所选保存在 pi 网关的 `gateway.json`。没有候选模型、或 `webSearch.allowedProviders` 不含它的搜索源跳过并说明原因。
- **写入时机**：只在 pi 网关运行时写入，接入或断开平台、Key 重新发放、端口变化时随节点一起改写，pi 网关停用（含退出）时还原。写入、切换与还原后提示“重新加载 pi 后生效”：pi-web-access 只在第一次读设置时缓存，要在 pi 里 `/reload` 或重开 pi。
- **还原**：网关记下每个写入的键和写入前的原文。关闭开关、断开对应平台、停用 pi 网关时，把仍是写入值的键还原（断开一个平台只还原它那几个键）；文件由网关创建、还原后为空时删除。键被外部修改后停止写入，开关行提示“web-search.json 被外部修改，已停止写入”，此时改搜索模型被拒绝；停用时被改的键保持原样。停止写入期间断开某个平台，照样逐键还原该平台仍是写入值的键，`searchRouting` 仍是写入值时去掉该搜索源，被外部改过的键保持原样；被改的只有该平台自己的键时，其余搜索源恢复正常写入。“重新写入”连同节点一起覆盖。写入与 `models.json` 同在一次带恢复记录的变更里，中断后在 Vela 启动或 pi 网关启停时收尾；收尾时对应平台的 Key 已被撤回的，这份文件保持原样。
- **文件位置**：沿用 pi-web-access 的查找规则。pi 目录是自定义的（`PI_CODING_AGENT_DIR`，或在 Vela 里设了其他目录）时用 `<pi 目录>/web-search.json`；否则 `XDG_CONFIG_HOME` 已设置时依次找 `$XDG_CONFIG_HOME/pi/web-search.json`、`~/.pi/web-search.json`，都没有时用前者；未设置时依次找 `~/.pi/agent/web-search.json`、`~/.pi/web-search.json`，都没有时用前者。写过之后固定在记下的路径，直到还原。
- **环境变量**：pi-web-access 让环境变量优先于设置文件：`DEEPSEEK_API_KEY`、`PI_DEEPSEEK_BASE_URL`、`OPENAI_API_KEY`、`XAI_API_KEY`、`GEMINI_API_KEY`、`GOOGLE_GEMINI_BASE_URL`。开关打开时，Vela 检查自己进程的环境，以及家目录下 shell 启动文件（`.zshenv`、`.zprofile`、`.zshrc`、`.zlogin`、`.bash_profile`、`.bash_login`、`.profile`、`.bashrc`、fish 的 `config.fish`）用 `export` 或 `set -x` 导出的变量名（不读取值）。发现时在对应搜索源一行提示“环境变量 X 会覆盖 Vela 写入的配置”，不再标“已写入”；shell 启动文件导出 `XDG_CONFIG_HOME` 或 `PI_CODING_AGENT_DIR` 而 Vela 自己没有时，开关行提示它可能让 pi-web-access 改读其他位置的配置。Windows 不检查 PowerShell profile；pi 从其他方式启动（终端程序自己的环境、launchd 等）继承的变量 Vela 看不到，以 pi 里的实际搜索为准。
- **影响范围**：pi-web-access 的 DeepSeek 网页抓取、Gemini 的视频理解（含上传）、网页读取与搜索共用这组 Key 和地址，开关打开后也改走 Vela 的对应网关。

### 仅为 pi 开启

Codex、Claude Code、Antigravity、Grok Build、DSH 的网关页在“启用”右侧有“仅为 pi 开启”按钮：该平台的网关只为 pi 的接入运行，不接管该平台的客户端。pi 不是本实例启用的平台、或所选实例早于 v0.60.0 时不显示；服务器版没有 Antigravity，命令也拒绝；pi 自己的网关页没有这个按钮。

- **开启**：网关绑定共享监听并开始调度，供应商队列、并发、RPM、熔断、额度、冻结与无尽模式照常生效，但不写该平台客户端的任何文件：不改 Codex／Grok 的 `config.toml`（“接管模型列表”也不写）、Claude Code 的 `settings.json`（含提示头与流看门狗）、Antigravity 的 `agy.env` 与 shell 函数、DSH 的 profile，也不留恢复事务。同时打开 pi 对该平台的接入（同上文“打开”），pi 网关未启用时按钮右侧提示“pi 网关未启用，接入节点将在其启用后写入”。按钮呈按下状态，“启用”仍是“启用”；诊断栏显示“仅为 pi 运行”，快捷面板显示“仅 pi 运行”。
- **只服务 pi**：只转发带该平台“pi 接入”Key 的请求，用量记在这把 Key 名下。该平台的本机 Key 和其他访问 Key 返回 503，错误码 `PI_ONLY`，信息“<平台> 网关仅为 pi 开启”；它们的 WebSocket 握手同样返回 503，已建立的 Responses WebSocket 在下一轮开始前以 1013 关闭。
- **再按一次**：停止该平台网关。没有接管过任何文件，不需要还原；pi 的接入保留，pi 网关页显示目标网关未启用。
- **按“启用”**：在运行中改为正常接管，照常写入客户端配置，之后所有请求照常服务；pi 正在进行的请求不中断。DSH 的“导入并接入”、Grok 的“接入当前配置”同理。
- **正常启用时按下**：按停用的规则还原客户端配置（只还原未被外部改动的受管值，Antigravity 移除 shell 函数与 `agy.env`），网关继续运行并改为只服务 pi，同时确保 pi 接入已打开；正在进行的请求照常结束。还原失败时提示错误，未完成的配置事务按停用失败的规则处理。DSH 接入了多个 profile 时，全部还原成功后才改为只服务 pi；其中一个还原失败时，已还原的保持还原，其余 profile 仍接入网关并照常得到服务，模式不变（重启后也按正常接管恢复），处理冲突后再按一次即可。
- **退出与重启**：`gateway.json` 记下 `piOnly`，下次启动（桌面版与服务器版）恢复为仅为 pi 运行；有未完成的配置事务时不启动并提示先处理。正常模式的恢复规则不变。Codex 处于官方账号连接时也可以仅为 pi 开启，开启官方连接也不会停止它。
- **限制**：仅为 pi 运行期间不能导入 Grok 配置（提示“Grok 网关正仅为 pi 运行，请先停用再导入”）；切换为仅为 pi 时，Responses 以外已经建立的 WebSocket 连接不会断开，到任一端关闭为止。共享端口仍要等全部网关（含仅为 pi 运行的）停止后才能修改。

### 导入

网关页“添加”旁的“导入”打开“导入供应商”，分两组列出可导入的供应商：“pi 配置”是 pi 自己 `models.json` 里的 provider，Vela 写入的节点（`vela`，以及 `vela-codex`、`vela-claude` 等各平台节点）除外；“CC Switch”是 CC Switch 里各应用的供应商卡片。每项标出状态：可导入、“已导入”、“需填写 Key”（可就地输入）或“无法导入”（附原因）；可“全选可导入”“重新读取”，“导入所选”后逐项显示已导入、失败或已跳过。所选实例早于 v0.59.0 时没有这个按钮；早于 v0.60.0 的实例还会列出其他平台网关的供应商，这些项不显示、不导入。

- **独立副本**：每项导入为 pi 网关的一家新供应商，排在列表最后，带走地址、Key、协议、认证方式和来源写明的模型（作为白名单，没写明的不限模型），之后与来源互不同步。其他平台的网关不再是导入来源：pi 经各自的 Vela 节点使用它们。以前从其他平台导入的供应商保持不变。
- **重复判断**：地址、Key、协议和请求头都相同的视为同一家，标“已导入”；CC Switch 里与前面已列出的项相同的（CC Switch 同步过去的 pi 节点、Claude Code 与 Claude Desktop 的同一家）不再列出。名称与已有供应商重复时加“ (<来源>)”：pi 配置为“ (pi)”，CC Switch 为卡片所属的应用，如“ (Codex)”。
- **pi 配置**：按“地址＋api＋合并后的请求头”把一个 provider 的模型分成几组，每组一项，多组时名称加“ · N”；`authHeader: true` 的 Messages provider 改用 Bearer。Key 是 `!命令`、内插了变量或引用了未设置的环境变量时不执行、不解析，标“需填写 Key”；请求头有同样情况，或 Gemini 协议的 provider 设了 `authHeader` 时标“无法导入”（后者提示“Gemini 协议的 authHeader 无法导入，请手动添加并设置 Authorization 请求头”）。没有 `baseUrl` 的 provider（只覆盖 pi 内置 provider 的设置）不列出。`models.json` 无法解析时提示“pi 的 models.json 无法解析，未列出其中的供应商”，CC Switch 一组照常列出。
- **CC Switch**：读 Vela 运行用户家目录下的 `~/.cc-switch/cc-switch.db`，只读打开，不写入、不在旁边留下文件；没有数据库时读旧版的 `~/.cc-switch/config.json`。都没有时这组显示“未找到 CC Switch”，读不出时显示原因，没有可导入的卡片时显示“CC Switch 中没有可导入的供应商”。每张卡片按它所属应用自己的配置读出地址、Key、协议和模型，项上标出应用名：

  | 应用 | 协议 |
  | --- | --- |
  | Claude Code、Claude Desktop | Messages；卡片设了 `apiFormat`（CC Switch 路由后的上游格式）时按它，开了 OpenRouter 兼容模式时为 Chat Completions。`ANTHROPIC_AUTH_TOKEN` 改用 Bearer，`ANTHROPIC_API_KEY` 用 x-api-key |
  | Codex | 按 `apiFormat` 或当前 provider 的 `wire_api`：chat 一类为 Chat Completions，anthropic 一类为 Messages，其余为 Responses |
  | Grok Build | 默认模型的 `api_backend`（或 `apiFormat`） |
  | Gemini CLI | Gemini |
  | Antigravity | 网关 `wireProtocol` 为 `openai` 时为 Chat Completions，否则为 Gemini |
  | pi、Oh My Pi、OpenClaw、MiniMax Code、DSH | 节点的 `api`，与 pi 配置相同 |
  | OpenCode、ZCode | npm 包或 `kind`：anthropic 为 Messages，openai-compatible 为 Chat Completions，openai 为 Responses，google 为 Gemini |
  | Hermes、Kimi Code、Qoder CLI、Copilot CLI | 卡片的 `api_mode`、`provider.type` 或 `protocol` |
  | WorkBuddy | Chat Completions |

  官方登录卡片（类别为官方，或由 CC Switch 管理登录的 Codex、Grok、Copilot 账号）、pi 卡片里的 Vela 节点、没有地址或协议认不出的卡片，以及 CodeBuddy 等其余应用的卡片不列出。pi 与 Oh My Pi 卡片的 Key 和请求头按 pi 配置的规则读；其余应用的 Key 按原文导入、不带请求头，卡片没有 Key 时标“需填写 Key”（“未配置 Key”）。
- Key 只留在 Rust 内；预览 10 分钟内有效。

同一把上游 Key 导入后在两个平台的网关各自计并发、RPM、熔断与额度，合计上限等于翻倍；只接受 Codex 或 Claude Code 请求特征的上游可能拒绝 pi 的请求，导入后用“连接测试”确认。

### 请求

- **按协议分流**：`/v1/responses`、`/v1/chat/completions`、`/v1/messages` 与 Gemini 的 `/v1beta/models/<模型>:generateContent`／`:streamGenerateContent` 只交给协议相符的供应商；Gemini 的请求模型取自地址。网关不转换协议。带 `Upgrade` 头的请求一律返回 400 `WS_UNSUPPORTED`“pi 网关不支持协议升级”，不发往任何供应商。
- **Messages 认证**：pi 供应商选 Messages 协议时，API 表单有“认证方式”：x-api-key（默认）或 Authorization: Bearer。地址含 `/publishers/anthropic` 的按 Claude on Vertex AI 转发（见“Vertex AI Key”），不论认证方式都改用 `x-goog-api-key`；pi 的表单没有“接入方式”分段，Vertex 地址需手填。
- **网关自己的错误**：网关就地返回的错误按 pi 请求的协议成形：Messages 路径为 `{"type":"error","error":{"type","message"}}`，Gemini 路径为 `{"error":{"code","message","status"}}`（`code` 是数字状态码），OpenAI 两种路径保持网关原有的 `{"error":{"type":"vela_gateway","code","message"}}`。pi 只看消息判断是否重试：重试也不会有结果的错误（等待预算耗尽、网关已停止、请求已取消）消息以 `out of budget: ` 开头，确认额度耗尽的以 `insufficient_quota: ` 开头。上游返回的错误原样转给 pi。其他客户端的行为不变。
- **无尽模式**：pi 供应商开启无尽模式时，四种协议的流式请求都先向 pi 返回 200 开流，每 5 秒发一次保活（Messages 为 `ping` 事件，其余为 SSE 注释行），避免 pi 因长时间收不到数据而放弃；开流后上游仍拒绝的，以该协议的错误事件结束，消息前加上游状态码（如 `400 …`），供 pi 判断。风控代码默认为空。
- **连接测试**：pi 还没经网关发过请求时，用本机已安装 pi 的版本组出 User-Agent，见[账号与客户端配置](clients.md)的“供应商测试与检测”。Gemini 协议的供应商只做连接测试。

### 新线程

pi 供应商第二行只有“新线程”（Gemini 协议的供应商没有，开启会被拒绝：“Gemini 协议的请求不带会话标识，不能接收新线程”），编辑弹窗里为“接管新线程”。“压缩后接管”以及压缩、辅助、搜索请求接管不适用于 pi：pi 的压缩与分支摘要请求不带会话标识，网关无法把它们与对话对应。

- **什么时候生效**：只在自动模式下、且至少一家供应商开启“新线程”时生效；全部关闭时每个请求都从队首选，不建立归属。
- **对话的识别**：依次看 `session-id`、`session_id`、`x-session-affinity` 请求头（节点的 `sendSessionAffinityHeaders` 让 pi 带上它们），只保存摘要。归属按“协议＋会话”记录：同一个会话换用另一种协议的模型，在那种协议里是另一段对话，各自回到原来的供应商。不带会话标识的请求（压缩与分支摘要、Gemini 请求、不进提示缓存的对话）不属于任何对话，从队首选，不受“新线程”限制。
- **新线程**：对话的第一轮优先交给开启“新线程”的供应商，之后固定在承接它的供应商；第一次见到就已带历史的对话（开启开关之前开始的、或恢复的会话）交给没有开启“新线程”的供应商。归属记录保存在 `~/.vela/pi/conversation-owners.json`，7 天未活动即过期。
- 某种协议只有开启了“新线程”的供应商时，该协议下已有历史的对话没有可承接的供应商，请求被拒；每种用到的协议请至少保留一家没有开启“新线程”的供应商。
- 换到另一家供应商后，该对话在原供应商的提示缓存不再命中。

## DSH 模型映射

DSH 只展示两个官方入口：`deepseek-flash`（DeepSeek-V4.1-Flash）和 `deepseek-v4-pro`（DeepSeek-V4-Pro）。每家 DSH 供应商独立保存 Flash／Pro 映射，可从已发现模型下拉选择或手填；唯一匹配时预填，无法确定时留空。每次上游尝试按目标供应商重新写入实际模型 ID，切换供应商后重新映射。Pro 不自动降级为 Flash；没有可用映射时返回明确错误。手动模式固定当前供应商，自动模式复用队列、冷却和熔断，在余额耗尽、账号禁用、认证失败、限流、服务错误且可安全重放时尝试下一家；已发送请求的首字节超时不自动重发；已经输出后不重放。

DSH 受管路由使用 `input` 声明输入能力：Flash 为文本和图片，Pro 为文本。Chat Completions 明确设置 `maxTokensField: max_tokens`、`requiresReasoningContentOnAssistantMessages: true`、`thinkingFormat: deepseek`、`supportsStore: false`、`supportsDeveloperRole: false`，官方模型缺少思考能力声明时补齐 off／low／high／max。字段依据 [DeepSeek Chat Completions](https://api-docs.deepseek.com/api/create-chat-completion/) 与[思考及工具回合说明](https://api-docs.deepseek.com/guides/thinking_mode/)；工具回合保留 `reasoning_content`。

保存设置、同步及重启通过现有事务更新全部已接入 profile（desktop、web、headless），先按旧快照检查受管归属，再同时更新配置和快照。DSH 流静默默认 `streamIdleTimeoutMs: 300000`，`retryPolicy.maxRetries: 0`，由网关统一重试。DSH 与 Grok 长期快照只保留受管字段及恢复所需信息，恢复时合并当前文件并保留其他凭据与未知字段；旧快照先完成遗留事务恢复，临时完整恢复日志仍按事务完成流程清除。

## 无尽模式

Claude、Codex、DSH 和 pi 供应商的添加／编辑弹窗都有“无尽模式”开关，默认关闭；Grok 供应商没有。开启后，请求固定在本次选中的供应商上持续重试，直到成功、客户端断开、网关停止，或该供应商被移出队列（见“移出队列后的在途请求”），不受“最大重试次数”“排队与重试等待”预算和“最多等待请求”限制；候选全部开启无尽模式时，首次准入也不受“排队等待”时限约束。重试期间的失败不累计连续熔断计数、不进入熔断 Open 状态，也不设置容量或限流冷却，但保留最近故障原因供面板告警与跳转关联日志；每次请求的超时、RPM、并发、冻结和停止照常生效。已交付业务内容后不重放。请求已发出之后没有等到结果（“首字节”时限内没有响应头，或响应头已到而正文在输出前超时、中断）时，只有模型调用（生成、压缩、搜索、Token 计数）和 `GET`／`PUT`／`DELETE` 这类重复执行结果不变的请求会重发；其余 `POST`（如创建文件、上传、批次）可能已经在供应商那边执行，按未开无尽模式时的规则处理，不在原供应商重发：没有响应头的返回 504 `FIRST_BYTE_TIMEOUT`“未自动重放”，由调用方确认后再决定是否重试，这类失败同样不计入该供应商的熔断。“完整响应后发送”的重试也只限这些可重发的请求。模型调用的重发不看请求内容：带 `conversation` 的 Responses 请求如果第一次其实已经完成，重发会在该会话里多留一轮。Codex 只覆盖 HTTP 请求，Responses WebSocket 轮次不使用无尽模式。普通、压缩、辅助和搜索四条队列都适用。

重试分三类，间隔在同一弹窗分别填写：

| 类别 | 适用的失败 | 间隔 |
| --- | --- | --- |
| 风控重试 | 上游状态码在该供应商的“风控代码”内，或成功响应内嵌同一代码 | “风控重试”，默认 33 秒，随“动态强度”变化 |
| 限流重试 | HTTP 429；内容被判定为限流的拒绝（不论状态码，含成功响应内的 429 代码与 `rate_limit_error`）；会自行恢复的额度窗口（日／周／月额度、Key 的时间窗限额） | “限流重试”，默认 33 秒，随“动态强度”变化 |
| 普通重试 | 其余会重试的失败：连接失败（含 TLS 握手失败）、等待超时、5xx、529／过载、408、425，以及尚未交付的不完整响应 | “普通重试”，默认 3 秒，不随压力变化 |

“风控代码”是可编辑的状态码清单（400–599，最多 16 个，可留空），默认 Claude 为 `520`、DSH 为 `524`、Codex 与 pi 为空。表单列出同域名供应商近 7 天遇到过的 4xx／5xx 状态码，各带出现次数和错误分类，勾选即加入清单；已在清单里但近期没有遇到的显示“未遇到”。列表之外的状态码填在“其他代码”，以空格或逗号分隔；近期没有任何报错记录时只有“风控代码”输入框，并提示“暂无已遇到的报错”。清单内的状态码一律在原供应商重试，不看响应内容；例外只有模型不可用，Codex 线程被其他供应商接管的那一轮遇到压缩上下文不兼容，以及带能力需求的请求遇到请求本身的错误（见“特殊接口能力”的“直接返回客户端的错误”）。余额不足、计费、认证和权限类拒绝，以及参数错误、请求过大、安全拒绝等清单外的拒绝，仍直接返回客户端；确需重试时把对应状态码加入“风控代码”。上游表示模型不可用时，即使状态码在清单内也不在原供应商重试：请求立即转给其余支持该模型的供应商，不等间隔，已做的尝试不计入重试次数；没有其他候选时把错误返回客户端。“限流重试”未单独保存时沿用“风控重试”的秒数。三个间隔只由这里的设置决定，不采用上游的 `Retry-After`；最短按 1 秒、最长按 86400 秒计。状态与日志把清单命中标为“风控重试”，限流标为“限流重试”；已有具体限流分类的（如每分钟请求数）保留原分类。

“限流静默”（默认 8 秒，可填 0–86400，0 为不限制）是供应商限流之后、向它发出下一个请求之前至少要隔的时间。无尽请求收到 HTTP 429、成功响应内嵌的 429 代码，或其他归入限流重试的拒绝时开始计时，429 列在“风控代码”里也一样；期间再次被限流则重新计时。静默期间不向该供应商发出任何请求：正在等待的无尽重试原定更早发出的顺延到静默结束，其余的保持原定时间；新请求与本地 RPM 用满时同样处理，固定在该供应商排队，不换商、不计熔断。静默只记在内存中，“重置熔断”或停止网关即清除。

“动态强度”（0–10，默认 5）让风控重试和限流重试的间隔随供应商当下的压力伸缩，普通重试不随压力变化。压力 n 为该供应商处理中的请求数加上正在等待无尽重试的请求数；基准倍率 `r = max(clamp(2(n−2)/9, 1/5, 5/3), n/15)`，实际倍率为 `r^(强度/5)`，实际间隔为设定秒数乘以实际倍率，最短 1 秒。设定 33 秒、强度 5 时（未计下文的随机延长）：

| 压力 n | 间隔（秒） |
| --- | --- |
| 1–2 | 6.6 |
| 3 | 7.3 |
| 4 | 14.7 |
| 5 | 22 |
| 6 | 29.3 |
| 7 | 36.7 |
| 8 | 44 |
| 9 | 51.3 |
| 10–25 | 55 |
| 30 | 66 |
| 60 | 132 |

强度 10 时倍率取平方，强度 0 为固定间隔且不错开。同一供应商的风控／限流重试错开放行，相邻两次至少相隔“实际间隔 ÷ 压力”：10 个请求同时被拦时，依次在约 55、60.5、66 秒……后重试。

强度大于 0 时，每次无尽重试另有 0–20% 的随机延长，避免重试按固定节拍回到供应商：三类重试的间隔和该次重试要等的限流静默按同一比例延长，只延长不缩短；比例在重试登记时抽取一次，之后设置变化引起的重算沿用它。强度 0 时三类间隔和限流静默都严格等于设定值。

开关、三个间隔、限流静默、风控代码和动态强度保存后立即生效：进行中的请求从下一次尝试起采用新设置，正在等待重试的请求立即按新间隔重算，快捷面板的倒计时随之变化，新间隔已过的立即发出。等待期间更换该供应商的 Token 或地址，请求用最新版本继续，正在等待的风控／限流重试从保存那一刻起按上文的错开间隔依次放行，不同时发出；“重置熔断”让该供应商正在等待的重试立即全部发出。以下情况仍把错误返回客户端：网关停止；等待期间供应商被删除，或修改后不再提供该模型；候选里混有未开启无尽模式的供应商时，首次排队仍受“排队等待”限制；未开启“完整响应后发送”时，已交付部分输出后的中断只能以错误帧结束。

连接失败时若“断网探测与暂存”开启，重试前先探测该供应商：网络通则照“普通重试”间隔重试；判定不通后请求转为“断网暂存”，恢复后立即重发，不再等间隔（见 Codex 一节的“故障策略”）。未消耗 Token 的上游拒绝和等待超时不写入用量统计；成功、实际消耗和异常日志保留，历史数据不改写。

已知限制：

- 提前开流只用于 Claude 的流式 Messages 和 pi 的四种协议（见“pi”）；Codex 与 DSH 不提前开流，等待过久时客户端自身的超时可能先到。
- 等待超过 15 分钟时 Claude Code 会结束后台子代理，网关不处理这一情况。
- Codex 线程被其他供应商接管的那一轮遇到压缩上下文不兼容时，错误返回 Codex。
- 未开启“完整响应后发送”的请求一开始输出就离开快捷面板的等待列表。

## 压缩、辅助与网络搜索请求接管

供应商的 API 表单有“接管压缩请求”“接管辅助请求”“接管网络搜索请求”“接管网页抓取请求”四个独立开关，各客户端提供的不同：Claude 与 Codex 供应商有前三个；Grok 供应商只有“接管网络搜索请求”，并且只在 API 协议为 `responses` 时提供；DSH 供应商有“接管网络搜索请求”和“接管网页抓取请求”，不设搜索模型和思考强度；Antigravity 供应商只有“接管网络搜索请求”，同样不设搜索模型和思考强度；pi 四个都没有。添加供应商时，该客户端提供的接管开关默认全部勾选（Claude、Codex、Grok 与 Antigravity）；DSH 的两个开关只在地址为 DeepSeek 官方（`api.deepseek.com`）或类型为“DeepSeek 账号”时默认勾选，其他中转地址默认不勾选，表单里这两个开关在手动改动之前随地址和类型变化。不经表单建立的供应商（首次导入、CC Switch 链接、Grok 与 DSH 的“导入并接入”）取同样的默认值，Grok 的同样只在协议为 `responses` 时勾选；已有的供应商和“创建副本”得到的副本保持原设置。它们与 Codex 供应商行上的“压缩后”“新线程”不同：那两项决定线程此后归哪家供应商（仍默认关闭，pi 的“接管新线程”同样），这里只把单个请求交给指定的供应商处理，线程归属不变。

同一表单在这些开关之前有“处理普通请求”，默认开启；关闭后这家供应商只承接下面勾选的接管请求，称为“仅特殊请求”的供应商，见下文“仅特殊请求的供应商”。

网关内部因此有五条队列：普通队列、压缩队列、辅助队列、搜索队列和抓取队列。普通队列是处理普通请求的供应商：自动模式下为**已加入队列**（`队列` 开关开启）的那些，手动模式下只有当前选中的一家。其余四条队列各由开启了对应开关的承接方组成，排列顺序固定：先是已入队的“仅特殊请求”供应商，再是普通队列里开启该开关的供应商，两组各按供应商列表顺序。手动模式下，承接方因此是“仅特殊请求”的供应商加上当前选中的那一家（它开了对应开关时），其开启的接管模型与思考强度照常生效。移出队列不清除已保存的接管开关，重新加入队列后自动恢复。未加入队列的供应商不会承接任何请求；若仅有未入队供应商勾选了某类接管，该类请求仍按普通队列（或原会话辅助归属）处理，不会误判为空队列返回 503。某一类请求有承接方时先交给承接方，承接方都没有完成时回到普通队列（见下文的处理顺序）；等待或重试期间承接方被移出队列的，同样换下一家承接方或回到普通队列。一家入队供应商可以同时在多条队列里，这些队列共用它的并发与 RPM 上限、白名单、冷却和熔断状态；DSH 的搜索与抓取请求的限流和故障单独计，见下文“DSH 的搜索与抓取”。不是每家供应商都能执行网络搜索或网页抓取，这两个开关只在供应商确实支持时开启。

| 请求 | 识别依据 |
| --- | --- |
| 压缩（Codex） | 路径为 `/responses/compact`、`/v1/responses/compact`，或请求带 `compaction_trigger` |
| 压缩（Claude Code） | 非空的 `x-claude-code-compaction` 请求头 |
| 辅助（Codex） | `/responses`、`/v1/responses` 上，`x-openai-subagent` 为 `guardian`、`memory_consolidation`，或 `x-codex-turn-metadata` 的 `thread_source` 为 `guardian_review`、`memory_consolidation`、`thread_title`、`system`、`ambient_suggestions`，或其 `request_kind` 为 `memory`：自动审批、记忆整理、线程标题与摘要、后续提问建议 |
| 辅助（Claude Code） | `/v1/messages` 上的 `x-claude-code-request-class: auxiliary`：自动审批、标题、摘要等非主对话请求 |
| 网络搜索（Codex） | `/v1/alpha/search`、`/alpha/search` 的搜索请求；以及 `/responses`、`/v1/responses` 上强制调用 `web_search` 的请求：`tool_choice` 指名 `web_search`，或为 `required` 且声明的工具只有 `web_search`（pi-web-access 经 Codex 接入搜索时就是这样发的） |
| 网络搜索（Claude Code） | `/v1/messages` 上，请求体 `tools` 里有 `type` 为 `web_search` 或以 `web_search_` 开头（如 `web_search_20250305`）的工具：WebSearch 工具执行搜索时另发的请求。pi 经 Claude 接入发来的请求不算 |
| 网络搜索（Grok Build） | `/responses`、`/v1/responses` 上，请求体 `tools` 非空，且每一项的 `type` 都是 `web_search`（或以 `web_search_` 开头）或 `x_search`：`web_search` 工具执行搜索时另发的请求；`tool_choice` 强制调用 `web_search` 的请求同样算 |
| 网络搜索（Antigravity） | Gemini 的模型接口上（`countTokens` 除外），声明的工具只有 `google_search`（含 `googleSearch`、`google_search_retrieval` 等写法），或 `toolConfig` 强制调用它 |
| 网络搜索（DSH） | `POST /v1/tools/search`：`web_search` 工具执行搜索时发往搜索接口的请求 |
| 网页抓取（DSH） | `POST /v1/tools/fetch`：`web_fetch` 工具读取网页时发往抓取接口的请求 |

识别依据都由客户端自己给出，网络搜索只看请求声明的工具类型，DSH 的两类只看请求方法和路径（方法不是 POST 或路径不完全一致的不算），网关不读对话内容；用户或代理正在工作的线程，以及未列出的线程用途，一律按普通请求处理。Claude Code 的两个请求头在网关接管其设置期间才会发送，启用后需要重新打开 Claude Code。

一个请求只归入一类，依次按压缩、网络搜索、辅助判断。网络搜索只在有承接方开启“接管网络搜索请求”时才单独归类（手动模式下看当前选中的供应商和“仅特殊请求”的供应商）：Claude Code 的搜索请求同时带辅助请求头，没有供应商开启时仍按辅助请求处理；Codex、Grok 与 Antigravity 的搜索请求没有供应商开启时按普通请求处理。DSH 的搜索与抓取各看各的开关，没有供应商开启时同样按普通请求处理：走普通队列，转发到供应商的搜索或抓取接口。“是不是搜索请求”只看上表，与有没有承接方无关；它们照样带着各自的能力需求（见“特殊接口能力”）。Claude Code 主对话里声明的 WebSearch 是客户端工具，没有上述 `type`，对话本身不算搜索请求；pi 的对话可能声明服务端 `web_search` 供模型自行使用，所以 Claude 网关不把 pi 的请求归为搜索，Claude Code 的规则不变。

Grok Build 的 `web_search` 工具用单独的搜索模型发请求，由 Grok `config.toml` 里 `[models]` 的 `web_search`、环境变量 `GROK_WEB_SEARCH_MODEL` 或启动参数 `--web-search-model` 指定，Vela 不会代为设置。要让网关处理 Grok 的搜索，把它设为 `vela` 或某个 `vela/<模型 ID>`；指向其他模型时搜索请求不经过网关，开关不起作用。搜索请求固定走 Responses 协议，与该模型对话所用的 API 协议无关，只转发给 API 协议为 `responses` 的供应商。Grok 启用后端搜索（模型项的 `supports_backend_search = true`）时，搜索由对话请求自带的搜索工具完成，没有单独的搜索请求，对话照普通请求处理。

### DSH 的搜索与抓取

DSH 的 `web_search`、`web_fetch` 工具由 `deepseek-search-api`、`deepseek-fetch-api` 两个提供方执行时，向 `POST {地址}/search`、`POST {地址}/fetch` 发请求，默认地址是 `https://api.deepseek.com/v1/tools`，与对话请求不是同一个地址，也不用同一把 Key，所以默认不经过网关。

DSH 接入期间，某个工具有供应商可承接时（开启了对应开关的承接方：已入队的“仅特殊请求”供应商，以及自动模式下已入队、手动模式下当前选中的供应商），Vela 在每个已接入 profile 的 `cordis.patch.yml` 里写入一组设置，把这个工具指向本机网关：

| 工具 | `web-deepseek-api` 插件 | `web` 插件 |
| --- | --- | --- |
| 搜索 | `searchBaseURL: http://127.0.0.1:<端口>/v1/tools`、`searchApiKeyEnv: VELA_GATEWAY_KEY` | `searchProvider: deepseek-search-api` |
| 抓取 | `fetchBaseURL: http://127.0.0.1:<端口>/v1/tools`、`fetchApiKeyEnv: VELA_GATEWAY_KEY` | `fetchProvider: deepseek-fetch-api` |

- **整组写入、整组撤回**：一组三项一起写、一起撤回，两组互不影响。没有承接方（关闭开关、移出队列、切换模式或选中的供应商、删除供应商）或停用接入时，Vela 只撤回现值仍是自己写入的项：地址和 Key 引用移除，`searchProvider`／`fetchProvider` 恢复为写入前的值；为写入而新增的插件行在回到默认后一并移除。
- **只写在新会话走网关的 profile 里**：某个 profile 的实际默认供应商不是 `vela` 时（判断方式见“DeepSeek Harness”一节），它的会话不经过网关，Vela 不在其中写这两组设置，已经写入的按上一条撤回：`fetchProvider` 回到接入前的值（例如 DSH 自带的 `http`），`searchProvider` 回到接入前的值，接入前没有的就移除；不会改写成 DeepSeek 官方的搜索或抓取接口。在 DSH 里切回 `vela` 后重新写入，后台轮询只写这两组设置，不动路由和各层的默认供应商。写入与“网关页提示”都按 profile 各自判断，用的是同一个条件。访问 Key 的增删改不受这些状态影响。
- **用户自己设过的不覆盖**：一组里任何一项已有别的值时（`fetchProvider` 为 DSH 自带的 `http`，或已经等于 Vela 要写的值不算），整组都不写。DSH 只要地址和 Key 引用中有一项有值就改用自定义地址和 Key，只补 Key 引用会把本机网关令牌发到用户的地址。home patch 或旧版 `settings.yaml` 里有这两个插件的条目、插件行被禁用、重复、位于 `insert` 补丁内或配置含动态标签时，两组都不写。接入之后用户改动了其中一项的，下次同步时该组其余由 Vela 写入的项撤回，改动保留。此时该工具的请求不进入网关，开关不起作用，网关页给出提示。
- **导入时一并写入**：“导入并接入”从 profile 里读到并新建的供应商若是 DeepSeek 官方地址，默认开启这两个接管开关，并在同一轮把这两组设置写进 profile；其他中转地址的供应商默认不开启，不写。已有的供应商保持原设置。
- **同步时机**：接入、恢复、保存设置或模型映射，任何使某个工具“有没有承接方”发生变化的编辑，以及某个 profile 的默认供应商在 DSH 里改走或切回 `vela`（运行期间随后台轮询发现，见“DeepSeek Harness”一节）。降智检测的自动出队不改写 profile，留到下一次编辑时一并同步；其间该工具的请求没有承接方，按普通请求处理。已经在运行的 DSH 何时读到新写入的设置由 DSH 自己决定，没有生效时重新打开 DSH。
- **读不到 bundle 时**：桌面安装的 bundle 在应用包内无法读取，按 DSH 出厂配置处理（`web` 插件的 `fetchProvider: http`）。bundle 明确禁用其中一个插件或其配置含动态标签时，两组都不写。需要 DSH 版本带有 `web-deepseek-api` 插件。

进入网关后，这两类请求不带模型，不经过 Flash／Pro 映射，也不受白名单限制；请求体原样转发，认证换成供应商 Key，发往供应商 API 地址下的 `/tools/search`、`/tools/fetch`（供应商地址为 `https://api.deepseek.com/v1` 时即 `https://api.deepseek.com/v1/tools/search`）。它们不记入该客户端的业务 User-Agent。

搜索、抓取与对话在上游各有各的限流，所以这两类请求的限流、认证、连接和服务故障按“供应商＋工具”单独冷却和熔断，在供应商的模型健康里以 `web_search`、`web_fetch` 显示：不影响同一供应商的对话，搜索与抓取之间也互不影响。供应商自身因对话请求进入冷却或熔断时，工具请求同样等待；并发与本地 RPM 上限仍然共用。抓取不到内容的 404 和参数错误属于请求自身的错误，不计健康。故障时在承接方之间换下一家，承接方都没有完成时与其他接管请求一样回到普通队列（见下文的处理顺序）。

每个开关下分别设置这类请求在本供应商上怎么跑（DSH 的两个开关没有这些设置）：

- **压缩模型／辅助模型／搜索模型**：填写后，不论客户端请求什么模型，这类请求都改用该模型；留空沿用客户端请求的模型。输入时提示该供应商模型目录中的模型：先显示已保存的目录，同时向供应商查询一次当前模型列表并替换，查询失败或被限流时沿用已保存的；最长 256 个字符。白名单按实际使用的模型判断；Claude 供应商设有模型映射时，这里的模型同样经过映射。Codex 的搜索接口是资源请求，本身不带模型：没有填写搜索模型时不受白名单限制。
- **思考强度**：选定后改写请求里的思考强度，不沿用原线程的；“跟随客户端”不改动。Codex 与 Grok 可选 `none`、`minimal`、`low`、`medium`、`high`、`xhigh`、`max`、`ultra`；Claude 可选 `low`、`medium`、`high`、`xhigh`、`max`，供应商地址在 `api.deepseek.com` 时另有 `none`（所选实例早于 v0.65.0 时没有）。改写的位置随请求的协议而定：Responses 写 `reasoning.effort`，Messages 写 `output_config.effort`，Chat Completions 写顶层的 `reasoning_effort`；所在对象的其他设置保留。`none` 表示关闭思考（DeepSeek 默认开启思考，强度为 high）：Responses 写 `reasoning.effort: "none"`；Messages 把 `thinking` 设为 `{"type": "disabled"}` 并移除 `output_config.effort`；Chat Completions 写 `reasoning_effort: "none"`，请求里已有 `thinking` 时一并换成 `{"type": "disabled"}`。其他强度不改动 `thinking`。
- **不含命令审批**（仅 Codex 的“接管辅助请求”）：勾选后，Codex 的命令自动审批（`x-openai-subagent` 为 `guardian`，或 `x-codex-turn-metadata` 的 `thread_source` 为 `guardian_review`）不按接管交给本供应商：先问其他承接方，没有时按普通请求选路，用客户端发来的模型和思考强度，不用这里指定的辅助模型（本供应商自己也处理普通请求时，仍可能作为普通请求收到它）；其余辅助请求照常承接。默认不勾选，所选实例早于 v0.65.0 时不显示。Claude Code 的辅助请求分不出是否含权限判断，没有这一项。

改写要求请求体是有效 JSON，否则返回 400；没有指定模型和思考强度时请求原样转发。关闭开关不清除已保存的模型和思考强度，重新开启时沿用。

被识别的请求按以下顺序处理：

1. **依次询问**：按上文的顺序（先“仅特殊请求”的供应商，再普通队列里开了开关的，各按列表顺序）把请求交给承接方，一次一家，使用该供应商指定的模型和思考强度。供应商此刻必须能承接：按实际使用的模型通过它的白名单，且不在冷却或熔断中。Codex 压缩请求优先交给线程当前归属的供应商（它也开了“接管压缩请求”时），排在所有承接方之前，让压缩结果在写入它的地方读回；Claude Code 的压缩请求先问“仅特殊请求”的供应商，对话当前归属的供应商只在普通队列的承接方里排最前；辅助与搜索请求不优先线程原供应商。没有空位（并发已满、本地 RPM 用满或处于限流静默）的供应商先跳过；失败或拒绝的，请求换到下一家承接方，重试次数和等待预算在下一家重新起算；承接方不在原地重试（上游给出的 `Retry-After` 也不等），开了无尽模式的除外。
2. **承接方没有空位时**：承接方都问过、没有一家完成，剩下的只是没有空位或在冷却，而普通队列此刻有供应商可以承接时，请求直接回到普通队列，不排队等承接方。普通队列此刻也接不了，才排队等待第一家仍可承接的忙碌承接方；其余都在冷却时，等待最早恢复的那一家。最长等待“排队等待”的秒数，并且比“排队与重试等待”预算早至少 1 秒结束，超时后回到普通队列；该供应商开了无尽模式时不限时。“普通队列此刻能不能接”按请求到达时的普通候选判断，并且只算线程规则允许这个请求去的供应商（例如没有线程标识的请求不算只接新线程或压缩后线程的供应商）；一旦开始等待，中途不因普通队列腾出空位而改道。
3. **回到普通队列**：承接方都没有完成（失败、拒绝、白名单不含实际使用的模型、没有该接口，或等待超时）时，请求按客户端发来的原样（原来的模型和思考强度）回到普通队列，照普通请求的规则重新选路、重试和等待：重试次数与等待预算重新起算，承接阶段失败过的供应商不因此被排除。普通队列也没有完成时，客户端拿到最后一次失败。承接方的失败与之后的尝试记在同一条用量记录里。

两种情况不回退：请求本身的错误（带能力需求的请求遇到的 400、404、413、422，见“特殊接口能力”的“直接返回客户端的错误”）直接返回客户端，不交给下一家承接方，也不回到普通队列；响应已经开始交给客户端之后不再改发。

开了无尽模式的承接方按无尽规则把请求留在自己这里重试，不交给下一家，也不回到普通队列。手动模式下，承接方是“仅特殊请求”的供应商和当前选中的供应商（它开了对应开关时），指定的模型和思考强度照样生效；回到普通队列的请求只发给当前选中的供应商。承接不改变线程归属；Codex 压缩由承接方完成后照常登记压缩窗口，“压缩后接管”规则继续适用。用量详情的路由判定显示“压缩请求由指定供应商承接”“辅助请求由指定供应商承接”“网络搜索请求由指定供应商承接”或“网页抓取请求由指定供应商承接”，每次尝试记在实际承接的供应商名下，模型为实际发送的模型。Claude Code 与 Grok 的搜索请求是普通模型请求，按 Token 计入用量，响应里供应商执行的服务端工具另加工具费（见[用量](usage.md)的“服务端工具费”）；Codex `/v1/alpha/search` 的搜索仍按“网络搜索”按次计费，DSH 的搜索与抓取分别按“网络搜索”“网页抓取”按次计费（见“用量”一节的按次计费说明）。搜索与抓取请求和其他请求使用同样的超时、重试和等待预算，没有单独的时限，失败照常计入承接供应商的熔断与健康状态（DSH 的两类按工具单独计）。

已知限制：

- Responses WebSocket 轮次、带 `previous_response_id` 的续接请求，以及请求体无法解析的请求不接管，照普通规则处理。
- 指定的模型不支持所选思考强度时，上游通常返回 400，该供应商视为没有完成，请求换到下一家承接方，都没有完成时回到普通队列。带能力需求的请求（如网络搜索）除外：400 直接返回客户端，见“特殊接口能力”。
- 排队等待只等一家：队列里有多家忙碌的供应商时，等第一家仍可承接的，不同时等待其余几家。
- 承接方都没有完成后，请求在普通队列按普通规则再走一轮，等待时间可能与承接阶段的叠加，最坏情况下返回错误所需的时间比以前长。
- “仅特殊请求”的供应商不承接 DSH 的文字识别、语音与文件接口，这些不属于接管的请求类型；要让它也承接，请打开它的“处理普通请求”。
- Codex 的压缩结果可能是只有原上游能读的密文：承接压缩的供应商与线程归属的供应商不是同一上游时，后续请求不一定能读取。需要保证可读时，只让同一上游的供应商承接压缩。
- 网关只核实强制搜索和只带搜索工具的请求是否真的搜索了（见“特殊接口能力”的“假通”），其中只有强制搜索的请求会把承接方记为不支持；搜索工具与其他工具并存的请求，承接方不搜索就直接作答时分辨不出，结果照常返回客户端。
- 用量记录不保存改写后的思考强度。

### 仅特殊请求的供应商

供应商表单的“处理普通请求”默认开启，位于接管开关之前（pi 没有这一项；所选实例早于 v0.65.0 时不显示）。关闭后，这家供应商只承接下面勾选的接管请求（压缩、辅助、网络搜索、网页抓取），不接普通对话，供应商行在名称旁标“仅特殊请求”：

- **承接顺序**：已入队时，在它勾选的每一类请求里排在普通队列的承接方之前（Codex 的压缩请求仍先问线程归属的供应商），手动模式下同样承接；移出队列后不承接任何请求。把已入队的供应商改为仅特殊请求时，正在排队等它的普通请求立即改投其他供应商，与移出队列相同。
- **不能选为当前供应商**：行上的“选择”停用（悬浮提示“仅承接特殊请求，不处理普通对话”），命令返回“该供应商仅处理特殊请求，不能选为当前供应商”。把选中的供应商改为仅特殊请求时，选中项移到列表里第一家处理普通请求的供应商。
- **不在普通队列里**：不占 P 编号，行上没有“压缩后”“新线程”，它的模型不进本地模型列表；不承接新线程、Responses WebSocket、压缩后接管和续接请求，停用或退出时也不写回它。
- **至少一项接管**：关闭“处理普通请求”而没有勾选任何接管请求时，表单拒绝保存：“不处理普通请求时，请至少勾选一项接管请求”。
- **响应归属**：它承接的请求产生的响应登记在它名下；之后带 `previous_response_id` 续接这份响应的请求属于普通请求，会被拒绝，不改发其他供应商。
- 并发与 RPM 上限、白名单、冷却、熔断和无尽模式照常生效。

降级到 v0.65.0 之前的版本时，旧版不认识这一设置，会把它当作普通队列成员；降级前请先把它移出队列。

## DeepSeek 官方 Key

DeepSeek 官方 API（`api.deepseek.com`）的 Key 可以一次添加到多个平台，专门承接压缩、辅助、搜索等特殊请求。Codex、Claude Code、Grok Build 与 DSH 的网关页在“添加”右侧有“DeepSeek Key”按钮（所选实例早于 v0.65.0 时不显示）；Antigravity 只有 Gemini 原生协议，pi 没有可接管的请求类型，都没有这个入口。

弹窗“添加 DeepSeek Key”里填一次“DeepSeek API Key”，“名称（可选）”留空时为 `DeepSeek`，再勾选要添加到的平台（默认全选当前实例显示的平台）。点“添加”后每个平台各添加一家供应商，每个平台的结果是已添加、已存在或失败，一个平台失败不影响其他平台。全部成功时弹窗关闭，并提示“已添加到 Codex、Claude Code；DSH 已存在”这样的汇总；有平台失败时弹窗保留，在汇总下逐行列出“平台：原因”，Key 留在输入框里，可点“重试”（已添加的平台这时算已存在）。某个平台已有地址在 `api.deepseek.com`、Key 相同的供应商时算“已存在”，不重复添加，也不改动原有的那一家。Key 与其他供应商的 Token 一样只保存在 Rust 一侧，结果里不带 Key。

添加出来的供应商都已加入队列、关闭“处理普通请求”（即“仅特殊请求”，不会被选为当前供应商）、并发与 RPM 不限，白名单为 `deepseek-flash` 与 `deepseek-v4-pro`；下表中指定了模型的承接请求，思考强度都设为 `none`（关闭思考）。各平台的其余设置如下，之后都可以在“编辑 API”里修改：

| 平台 | 地址与协议 | 承接的请求 |
| --- | --- | --- |
| Codex | `https://api.deepseek.com/v1`，Responses | 辅助请求（`deepseek-flash`，勾选“不含命令审批”）、网络搜索（`deepseek-v4-pro`）；不接压缩 |
| Claude Code | 表单显示为 `https://api.deepseek.com/anthropic`（保存的上游地址为 `…/anthropic/v1`），Messages | 压缩、辅助、网络搜索，均为 `deepseek-flash` |
| Grok Build | `https://api.deepseek.com/v1`，Responses | 网络搜索（`deepseek-v4-pro`） |
| DSH | `https://api.deepseek.com/v1`，Chat Completions | 网络搜索、网页抓取（工具接口，不设模型）；另预设两个官方模型的同名映射 |

地址在 `api.deepseek.com` 的供应商（不限于这个入口添加的）另有几条固定规则：

- **特殊接口能力**：设为“自动”时按 DeepSeek 实际提供的接口判断，见“特殊接口能力”的“三种设置”。Codex、Claude Code、Grok 发来的搜索由 DeepSeek 代为执行，网关照常核对是否真的搜索了（见“假通”）。
- **额度**：查询 DeepSeek 自己的余额接口，见[面板、额度与系统控制](controls.md)的“Key 额度”。
- **模型目录**：不论地址是哪种协议的写法（如 `/anthropic`），一律读取 `https://api.deepseek.com/v1/models`，Key 以 `Authorization: Bearer` 发送。
- **DSH 的官方地址供应商**：在 DSH 表单新建（或“导入并接入”时新建）官方地址的供应商时，预填 `deepseek-flash`、`deepseek-v4-pro` 的同名映射和白名单；已有的供应商改到官方地址时不预填。
- **pi 节点**：pi 网关里 Chat Completions 协议、所属供应商在官方地址的模型，写入节点时带上 DeepSeek 所需的模型级 `compat`（字段同 DSH 节点，见“接入其他平台”）。
- 计价不变。

已知限制：

- Codex 的压缩不能交给 DeepSeek：它没有 `/v1/responses/compact`（返回 404），所以 Codex 的 DeepSeek 供应商默认不勾选“接管压缩请求”。
- Claude Code 的辅助请求分不出是否含权限判断，DeepSeek 供应商承接 Claude Code 的全部辅助请求；Codex 可用“不含命令审批”把命令审批留给其他供应商。
- 仅特殊请求的供应商不承接 DSH 的文字识别、语音与文件接口；要让这把 Key 也承接，在 DSH 网关里打开它的“处理普通请求”。

## 账号型供应商

Codex 与 DSH 的“添加供应商”对话框有“类型”选择：普通供应商（地址加 Key）之外，Codex 可添加“ChatGPT 账号”，DSH 可添加“DeepSeek 账号”。账号型供应商默认不存在，只在用户自己添加后使用；它以用户在别处完成的登录转发请求，没有地址和 Key，对话框不显示 `base_url`、Key 与账号访问令牌，也没有“端点”页签；类型保存后不能修改。所选实例早于 v0.60.0 时不显示类型选择。以个人登录转发请求可能不符合相应服务的条款，请自行确认后使用。

两种账号都只读既有登录，Vela 不续期、不代为登录，不写回登录所在的文件，也不回落到普通 Key。供应商列表在名称旁标“ChatGPT 账号”或“DeepSeek 账号”，地址处显示绑定的账号或不可用的原因；账号不可用时该供应商不承接请求，队列中的其他供应商照常承接。额度显示“不可查询”。

### ChatGPT 账号

- **绑定**：在“绑定账号”中选择账号页已收录的一个 ChatGPT 账号（账号库 `~/.vela/accounts.json`），与 Codex 当前登录哪个账号无关。下拉列出账号名称与邮箱（没有邮箱时为工作区 ID），已过期的标“（已过期）”；下方显示登录有效期或不可用的原因。被绑定的账号从账号页删除后显示“绑定的 ChatGPT 账号已不在账号列表中，请重新选择”。
- **凭据**：每个请求都按当时的账号库取该账号的访问令牌与工作区 ID（账号库变化时重读）。访问令牌过期（按 JWT 的 `exp`）后不再承接请求，显示“ChatGPT 登录已过期，请在 Codex 官方模式下使用一次或重新登录该账号”。Codex 直连或在官方模式下使用该账号时会自行续期，Vela 把新令牌收进账号库后，下一个请求即恢复；也可在账号页对该账号“设备码刷新”。
- **转发范围**：只承接下列请求，转到 `https://chatgpt.com/backend-api/codex` 下的同名路径：`/v1/responses`（含 WebSocket）、`/v1/responses/compact`、`/v1/alpha/search`、`/v1/images/generations`、`/v1/images/edits`、`/v1/memories/trace_summarize`、`/v1/models`。其他路径（如 Chat Completions、Embeddings、Files）不把它列为候选。
- **请求头**：客户端发给网关的凭据换成 `Authorization: Bearer <访问令牌>` 与 `ChatGPT-Account-Id: <工作区 ID>`；客户端没有带 `originator` 时补上 Codex CLI 的 `codex_cli_rs`；`x-codex-*` 等其他请求头和请求体原样转发。
- **WebSocket**：每次建连（含重连）都按当时的登录认证。每轮开始前核对绑定关系与登录：账号过期、改绑到另一个账号、或该账号换成了另一个用户或工作区的登录时，以 1008（`ACCOUNT`）关闭这条连接，续轮不会转给另一个账号；同一份登录续期后的新令牌不影响已建立的连接。
- **特殊能力**：类型决定只支持 AlphaSearch、托管搜索与图片，其他能力一律不支持；能力的“自动／开／关”在类型与协议允许之后才生效。
- **模型**：白名单与模型列表取自 Codex 官方模型目录（与“接管模型列表”的“官方最新列表”同一来源），不用账号令牌查询。账号自身的 5 小时与每周额度见账号页。
- **计费**：记为订阅账号的请求，不按 Token 单价计费。
- **写回与停用**：账号没有可以写进 `config.toml` 的地址和 Key。停用或退出时按上文规则写回，但跳过账号型供应商：自动模式写回队列中最近成功或排在最前的普通供应商；手动选中账号型供应商、或队列里只有账号型供应商时，还原启用前的连接。网关关闭时选中账号型供应商只保存选择，不写 `config.toml`。改共享端口、停用后再启用、退出重启都不影响账号型供应商的绑定。
- **与官方模式、仅为 pi 开启共存**：官方账号连接期间不能正常启用 Codex 网关，账号型供应商不承接 Codex 自己的请求。“仅为 pi 开启”不受官方模式影响，无论两者谁先开启、退出重启后都照常恢复，这时账号型供应商照常承接 pi 经接入发来的请求。官方模式与账号型供应商可以用同一个账号：官方模式下 Codex 续期后的令牌收进账号库，账号型供应商随之使用。

### DeepSeek 账号

- **登录来源**：使用 DeepSeek Harness 自己的 DeepSeek 账号登录（DSH 目录 `.credentials.yaml` 中的 `deepseek-account-platform` 记录），每个请求都重新读取（文件变化时重读）；不读、也不回落到 DSH 为供应商保存的 API Key。DSH 未登录时显示“请在 DeepSeek Harness 中重新登录”。
- **转发范围**：只承接 DSH 的工具请求 `/v1/tools/search`（网络搜索）、`/v1/tools/fetch`（网页抓取）、`/v1/tools/asr`（语音识别）、`/v1/tools/tts`（语音合成），转到 `https://api.deepseek.com` 的同名路径；对话、文字识别、文件等其他请求不把它列为候选。语音识别与语音合成的成功判定、计量与重发同普通供应商，见“DSH 的文字识别、语音与文件”。新添加的 DeepSeek 账号默认勾选“接管网络搜索请求”“接管网页抓取请求”，优先承接搜索与抓取；v0.65.0 之前添加的保持原设置，可自行开启，或把它排在队列前面。
- **请求头**：去掉网关凭据，带 `x-dsh-auth-token: <账号令牌>`、`x-client-platform`（macOS 为 `desktop-mac`，Windows 为 `desktop-win`，服务器版为 `web`，取值同 DSH）与 `x-client-version`（本机安装的 DSH 版本，找不到时不带）。
- **失效**：DeepSeek 回答 401，或错误中的业务码为 40003 时，这份登录标记为失效、不再发送，并提示“请在 DeepSeek Harness 中重新登录”；DSH 重新登录写入新令牌后自动恢复。那次失败照常计入供应商健康，熔断冷却结束后才会再被选用。
- **计费**：不是订阅，按官方单价计费：搜索与抓取按次，语音识别按秒，语音合成按字。
- **范围说明**：DSH 自己的 DeepSeek 账号模式另支持 Messages 与 Files 接口；Vela 的 DSH 网关走 Chat Completions，本版不承接这两类请求。

## 特殊接口能力

除了模型，有些请求还要求供应商具备某个特殊接口或服务端工具。网关为每家供应商的每项能力记一个设置，并按请求的需求选路；普通请求没有能力需求，不受影响。

| 能力 | 表单名称 | 需要它的请求 |
| --- | --- | --- |
| `alpha_search` | alpha search | Codex 的 `/v1/alpha/search`、`/alpha/search`。请求体带 `model` 时，白名单按这个模型判断；不带时按资源请求处理 |
| `hosted_search` | 内置搜索 | 必须由上游搜索网页的请求：`tool_choice` 指名 `web_search`、`google_search` 或 `deepseek_web_search`，或为 `required`（Messages 的 `any`）且只声明了其中一种；或者声明的工具全是托管搜索（含 `x_search`）、其中有网页搜索，且 `tool_choice` 不是 `none`。搜索工具只是可选（`tool_choice` 为 `auto` 且还有别的工具）的对话不需要 |
| `x_search` | X 搜索 | 声明了 `x_search` 的请求，不论是否强制 |
| `tool_search`、`tool_fetch` | 搜索、抓取 | DSH 的 `POST /v1/tools/search`、`POST /v1/tools/fetch` |
| `tool_ocr`、`tool_asr`、`tool_tts` | OCR、语音识别、语音合成 | DSH 的 `POST /v1/tools/ocr`、`POST /v1/tools/asr`、`POST /v1/tools/tts` |
| `files` | 文件 | Antigravity 与 pi（Gemini 协议）的文件接口；DSH 的 `/v1/files`、`/files`、`/anthropic/v1/files` 及其下的单个文件（含文档解析上传），以及引用已上传文件的对话 |
| `images`、`embeddings`、`cached_contents` | 图片、向量、上下文缓存 | 调用对应接口的请求 |

Responses WebSocket 的每一轮按该轮的请求体单独计算需求，续接的轮次也一样；首轮、断线重连和后续轮次在排队或等待期间，供应商改为不支持或被学到不支持，准入时同样不再交给它。带 `previous_response_id` 的轮次只发给前序响应所属的供应商：它不能承接本轮需求时，这一轮以 1013 关闭，不改发其他供应商，前序响应的归属不变，与 HTTP 的续接请求一样不换家。

### 三种设置

供应商表单的“特殊接口”区（编辑已有供应商时显示，默认收起）按平台列出相关的能力：Codex 为 alpha search、内置搜索、图片；Claude 为内置搜索；Grok 为内置搜索、X 搜索；Antigravity 为内置搜索、向量、文件、上下文缓存；DSH 为搜索、抓取、OCR、语音识别、语音合成、文件；pi 按 API 协议列内置搜索（Chat Completions 不列）。每项三选一：

- **自动**（默认）：官方主机（`api.openai.com`、`chatgpt.com`、`api.x.ai`、`api.anthropic.com`、`generativelanguage.googleapis.com`）视为支持；`api.deepseek.com` 按它实际提供的接口判断，alpha search、内置搜索、DSH 的搜索、抓取、OCR、语音识别、语音合成和文件视为支持，X 搜索、图片、向量和上下文缓存视为不支持（确实要用时设为“支持”）。其他地址先当作可能支持；上游答复表明不支持后，24 小时内需要这项能力的请求不再交给它，到期自动重新尝试。学到的结果只保存在内存中，退出 Vela（服务器版为重启服务）或保存对该供应商的修改后清除。表单在这一项下方显示灰字“自动检测：不支持，HH:mm 后重试”。
- **支持**：始终可以承接，不因答复而改变。
- **不支持**：需要这项能力的请求不交给它，其他请求照常。

一个请求需要多项能力时，供应商必须每一项都可以承接。没有任何一家可以承接时返回 503 `NO_PROVIDER`“没有供应商支持此接口”。连接选中 v0.60.0 之前的实例时，表单不显示这一区，保存时也不发送能力设置。

### 端点不支持

带能力需求的请求收到以下答复时，判定这家供应商没有这个接口：

- 404、405 或 501，且正文不是 JSON；
- JSON 的 `error.code` 为 `model_not_found`，且消息提到 `deepseek-search`、`deepseek-fetch`、`deepseek-ocr`、`deepseek-asr`、`deepseek-tts` 这类工具虚拟模型；
- 消息含 `only available for OpenAI and Composite groups`；
- `error.type` 为 `not_found_error`，且消息含 `tools API`。

正文必须完整读到并能解码（截断或解码失败时不判定）。判定后，自动模式的供应商记为不支持（见上文）：只记请求所调用接口或所声明服务端工具对应的那一项能力，请求引用已上传文件、缓存所需的“文件”“上下文缓存”不因此记为不支持（例如用已上传文件新建缓存时缓存接口不存在，只记“上下文缓存”）；同时声明网页搜索与 `x_search` 时无法分辨缺哪一个，只记“X 搜索”。本次请求不再交给它（设为“支持”的也一样，只是不记），换下一家，接管队列中换承接方；这次失败不计入对话健康，也不计入 DSH 工具的健康，开了无尽模式也不留在原供应商重试。日志记一条“接口不受支持”。所有候选都没有这个接口时，返回 503 `NO_PROVIDER`“没有供应商支持此接口”，pi 的请求按它请求的协议成形。

不带能力需求的请求照原有的故障策略处理，404 等错误的分类不变。

### 直接返回客户端的错误

带能力需求的请求遇到 400、413、422，以及不符合上述判准的 404（例如 DeepSeek 抓取不到网页正文时返回的 JSON 404）时，这是请求本身的问题，换一家也一样：错误直接返回客户端，不换下一家，接管队列中也不交给下一个承接方；开了无尽模式、状态码列在“风控代码”里也一样，不在原供应商重试。上游表示模型不可用，或按内容归为限流、额度、认证等可重试的拒绝时，仍按原有规则处理。

### 假通

上游返回成功，却没有执行请求要求的搜索，称为假通。网关只核对两类请求：

- **强制搜索**：Codex 的 alpha search；`tool_choice` 指名搜索工具或为 `required`（Messages 的 `any`）。
- **只带搜索工具**：声明的工具全是搜索工具，`tool_choice` 为 `auto` 或没有给出，例如 pi-web-access 的 xAI 搜索（`web_search` 与 `x_search`）和 Gemini 只带 `google_search` 的请求。模型可以合法地不搜索。

搜索工具与其他工具并存、由模型自行决定的对话不核对，一般对话也不核对。网页搜索与 X 搜索分开判断：

- 网页搜索：Responses 的 `web_search_call`（搜索动作）、Messages 的 `usage.server_tool_use.web_search_requests`、Gemini 的 `groundingMetadata.webSearchQueries`，有一项即算执行了搜索；
- X 搜索：Responses 的 `x_search_call`；
- alpha search：响应体没有 `results` 字段，且 `output` 缺失或是空字符串时算没有服务；空列表算成功。

请求只指名 X 搜索时只看 X 搜索，只指名网页搜索时只看网页搜索；两者都声明而都没有指名时，执行了其中一种即可。响应没有完整读到（中断、截断或计数不完整）时不判断。官方主机、DeepSeek 的 `deepseek_web_search`（响应里没有搜索计数）以及 Responses WebSocket 的轮次不核对；`api.deepseek.com` 只对 DSH 的请求算官方主机，Codex、Claude Code、Grok 等其他客户端发到它的搜索是由 DeepSeek 代为执行，照常核对。

判定为假通时，日志记一条“上游未执行搜索”，不计入健康：

- 强制搜索的请求：自动模式的供应商在这项能力上记为不支持（见上文的学习与到期）。
- 只带搜索工具的请求：不记为不支持，日志注明“未强制搜索，未标记为不支持”；之后同类请求照常交给它。

两类请求的后续处理相同：响应在交给客户端之前已经完整读到时（非流式响应，或开启了“完整响应后发送”），而本次请求还有下一家可以承接（接管请求为下一家承接方，或普通队列此刻可以承接），请求换下一家，没有下一家时把这个响应交给客户端；换家后其余供应商都失败（包括返回 400 等直接返回客户端的错误）时，客户端拿到的也是第一家这个没有搜索的成功响应，它的响应 ID 照常登记在第一家名下，之后带 `previous_response_id` 的请求发回这一家，不会落到普通队列的第一家（第一家是“仅特殊请求”的供应商时，这类续接被拒绝，见“仅特殊请求的供应商”）。响应已经开始交给客户端时，只记录、不重发。

## 供应商行操作

网关页每个供应商第二行右侧是一组图标按钮，悬浮显示名称，从左到右为“重置熔断”“连接测试”“编辑 API”“创建副本”“删除”。这一行不换行，操作按钮固定在右侧：空间不足时域名先收缩并省略，仍不够时并发、RPM、队列等胶囊在自己的区域内换行；“加入队列”与“已入队”等宽。该行正在保存时整组禁用。“删除”先确认。

“编辑 API”打开供应商编辑弹窗，顶部按分页切换，各分页分别保存；有未保存的修改时切换分页会先询问，可选“取消”“放弃修改”或“保存”：选“保存”即保存当前分页，成功后进入目标分页，校验不通过或保存失败则留在原分页并显示原因。关闭弹窗时仍只确认是否放弃。

| 客户端 | 分页 |
| --- | --- |
| Codex、Grok Build、Antigravity、pi | API、白名单、端点 |
| Claude Code | API、白名单、模型映射、端点 |
| DSH | API、模型映射（Flash／Pro 映射）、端点 |

添加供应商时只有 API 表单，保存后才有其余分页。供应商名称在 API 分页最上方的“名称”栏修改，随 API 表单一起保存；供应商行上的名称不能就地编辑。Token 和“账号访问令牌”两栏各有显示按钮：栏里有刚输入的内容时直接显示输入，为空且已保存时点击才从本机读取已保存的值；再次点击、窗口隐藏或配置变化时清除，服务器实例上保存的值不能在本机显示。快捷面板的“编辑 API”打开主窗口的同一弹窗并停在 API 分页。

“创建副本”在没有其他实例时不经确认，直接在原供应商的下一位新增一家；添加过其他实例后先选目标——“此实例”或任一其他实例。选其他实例时副本加在那一边列表的最后，令牌由两端的 Vela 程序经 SSH 通道直接传递、不经过界面；目标离线或版本早于 v0.42.0 时报错，不重试。Antigravity 网关的供应商只能在本实例创建副本。建在本实例的副本名称为原名加“ (copy)”（超过 120 字符时截短原名），建到其他实例的沿用原名。地址、Token、账号访问令牌、辅助端点、协议、白名单、模型映射、并发与 RPM 上限、队列状态、线程接管开关、“处理普通请求”、“查询额度”、压缩、辅助与网络搜索请求接管（含模型、思考强度和“不含命令审批”）和无尽模式等全部设置一并复制；副本是独立的供应商，熔断与健康状态、额度缓存、端点测速和用量从零开始，当前选择与路由模式不变。原供应商关闭了“处理普通请求”或“查询额度”，或勾选了“不含命令审批”，而目标实例早于 v0.65.0 时，旧版会丢掉这些设置，所以拒绝复制：“目标实例的 Vela 版本过旧，无法保留该供应商的“仅特殊请求”“不查询额度”或“不含命令审批”设置，请先升级目标实例”。

### 移出队列与切换选择后的在途请求

自动模式下仅已入队供应商、手动模式下仅当前选中的供应商允许承接业务请求或发起自动后台探测；已入队的“仅特殊请求”供应商在两种模式下都只承接它接管的那几类请求。关掉某家供应商的队列开关、从自动切为手动，或在手动模式下改选另一家供应商后，新请求不再发给失去资格的旧供应商，已经在它那里排队、等待或构建完待发送的请求也会在准入与实际发包前复核实时资格：一旦失去资格，等待立即结束，可重选的请求按此刻的有效候选重新选路，绝不向队列外或非选中供应商发出新的上游请求。适用于：

- 无尽模式的重试等待（风控、限流、普通三类），以及“完整响应后发送”丢弃不完整响应后的重发；
- 原供应商的 1、2 秒短重试、容量等待、本地 RPM 等待和并发排队，包括线程归属在该供应商或被压缩／辅助／搜索接管的请求；
- 断网暂存，以及暂存之前探测网络是否不通的那段等待；
- 快捷面板的“重发”；
- Codex Responses WebSocket 的首轮连接、同轮首事件前的断线重连，以及同一连接上的后续轮次（失去资格且无法在当前连接重选时以 1013／1008 关闭该轮）；
- 自动端点测速、自动指纹检测与 Codex 目录模板回源（失去资格时跳过或取消当轮剩余请求，保留上次完整测速结果；手动测速和手动检测仍可执行）。

改走有效候选后，请求按普通规则继续：无尽模式期间在原供应商的尝试不计入普通重试次数，“排队与重试等待”预算重新起算；本次请求中已明确拒绝它的供应商（余额、认证等）仍被排除；接管请求的承接方失去资格后换下一家承接方，没有下一家时回到普通队列。没有其他有效候选时，请求以原错误或 503 结束（WebSocket 以 1013 关闭），不会停下来等旧供应商重新入队。

边界说明：

- 已经发出、正在等待响应或正在输出的那一次请求不因移出队列而中断；若该次响应返回时供应商已失去当前模式资格，用量照常记账，但不把失去资格的供应商写为停用／退出恢复目标或最近成功供应商，它失败后的下一次发送按上面的规则处理。
- 手动模式下的普通请求严格只发给当前选中的供应商；接管请求另可交给“仅特殊请求”的供应商。
- 带 `previous_response_id` 的续接请求绑定产生前序响应的供应商：若该供应商已被移出队列（自动模式）或不是当前选中的供应商（手动模式），网关直接拒绝（HTTP 返回 `409 CONFLICT`，WebSocket 以 `1008`／`1013` 关闭），不会向队列外或非选中供应商发包。

## 图片、向量、文件与缓存接口

v0.60.0 起网关转发以下接口，每种接口对应一项供应商能力；能力设为“不支持”的供应商不参与这类请求的候选，设为“自动”的照常参与，官方地址视为支持。

| 接口 | 客户端 | 路径 | 能力 | 用量 |
| --- | --- | --- | --- | --- |
| 图片生成与编辑 | Codex | `POST /v1/images/generations`、`POST /v1/images/edits`（multipart） | 图片 | 记为“图片生成”，按模型计价 |
| 向量 | Antigravity、pi（Gemini 协议） | `POST /v1beta/models/<模型>:embedContent`、`:batchEmbedContents`（`/v1`、`/v1alpha` 同样） | 向量 | 记为“向量嵌入”，按模型计价 |
| 文件 | Antigravity、pi（Gemini 协议） | `POST /upload/v1beta/files`、`GET`／`DELETE /v1beta/files/<名称>`、`GET /v1beta/files` | 文件 | 不记 |
| 缓存 | Antigravity、pi（Gemini 协议） | `POST`／`GET /v1beta/cachedContents`、`GET`／`PATCH`／`DELETE /v1beta/cachedContents/<名称>` | 缓存 | 不记 |

文件与缓存只在 `/v1beta`、`/v1alpha` 下，`/v1/files` 等路径仍返回 404；Vertex AI 地址没有这两类接口，跳过该供应商。`files:register` 不转发。

- **模型与白名单**：图片和向量请求保留请求里的模型（图片从 JSON 或 multipart 的 `model` 读取，向量从路径读取），用于计价、模型熔断与用量；供应商的模型白名单只管对话模型，不拦这两类请求。请求里没有模型时按资源请求转发，用量记为未定价。
- **模型列表**：Vela 读取 Gemini 供应商的模型列表时保留每个模型声明的 `supportedGenerationMethods`。声明了 `generateContent` 的（或没有声明的）是对话候选；只声明 `embedContent`／`batchEmbedContents` 等、没有 `generateContent` 的是向量模型，不进白名单候选，但回答 `agy` 的模型列表会把它们按声明的方法排在对话模型之后。对话模型有声明时也按声明回答，没有声明的仍写 `generateContent`、`countTokens`。
- **重发**：上传（开始与传送数据）、新建文件和新建缓存不会在“不确定是否送达”时重发，响应头到达前连接断开时返回 502 `NETWORK`，不重试、不换家；向量与读取、删除可以重发，规则同其他请求。

### 资源归属

Gemini 的文件和缓存只存在于建立它的供应商那里，网关因此记录每个资源（`files/<id>`、`cachedContents/<id>`）属于哪个供应商、建立时用的是哪个端点，以及何时到期，保存在客户端数据目录的 `resources.json`（见[本地数据与恢复](data.md)）。

- **登记**：上传完成（或一次请求上传整份文件）、`POST /v1beta/files`、`POST /v1beta/cachedContents` 成功后，按响应里的 `name` 登记，到期时间取文件的 `expirationTime`、缓存的 `expireTime`；响应没有给出时，文件按 48 小时、缓存按 1 小时。单项 `GET` 和缓存的 `PATCH` 成功时按响应里的新到期时间更新（续期、缩短都同步），`DELETE` 成功后删除登记。登记在响应最后一个字节交给客户端之前完成，客户端拿到名称即可引用。
- **固定到原供应商**：单项 `GET`／`DELETE`（含文件的 `:download`）、缓存的 `PATCH`，以及生成、计数、向量与新建缓存请求体里引用的资源（`contents[].parts[].fileData.fileUri`、`systemInstruction`、`content`、`requests[]`、`generateContentRequest` 中同样的位置，和 `cachedContent`；驼峰与下划线写法都认），都只发给登记的供应商，并使用建立时的端点，不随端点测速或主端点切换改变。请求体按结构读取这几个字段，不扫描其他内容；`fileUri` 只有 Files API 的地址（`…/<版本>/files/<id>` 或 `files/<id>`）算作引用，网页、视频等其他地址照常路由。
- **不换家**：找不到登记（从未经网关建立、已到期或已删除）、所属供应商已删除或不在当前队列（手动模式下不是所选供应商）、对该能力设为不支持，或建立时的端点已被删除时，网关不转给其他供应商，直接返回 `400 RESOURCE_UNAVAILABLE`“资源所在供应商不可用，请重新上传”。一个请求引用的资源分属不同供应商时返回 `400 RESOURCE_UNAVAILABLE`“请求引用的资源分属不同供应商，请在同一供应商重新上传”；同一供应商的不同端点上的资源，按第一个引用的端点发送。
- **列表**：`GET /v1beta/files`、`GET /v1beta/cachedContents` 没有单一资源，按普通请求发给队列中第一家具备该能力的供应商，只列出那一家的资源，不合并多家。
- 不经网关直接在供应商处建立的资源没有登记，经网关引用时同样返回 400。

### 上传

Gemini 的可续传上传分两步：`POST /upload/v1beta/files`（`X-Goog-Upload-Command: start`）开始，供应商在响应头 `x-goog-upload-url` 给出传送数据的地址，客户端再向这个地址发送数据（`upload, finalize`），响应里才有文件名。

- 开始请求按普通请求路由到第一家具备“文件”能力的供应商。网关把响应头里的上传地址换成网关自己的地址 `http://<客户端访问网关所用的主机>/upload/v1beta/files?vela_upload=<随机令牌>`，并去掉 `x-goog-upload-control-url`；供应商的上传地址只保存在网关内存里，不交给客户端、不写盘，网关停止或 24 小时后失效。供应商给出的地址若在另一个主机上，按 pi 的做法改为同一路径接在供应商地址之后；不是 `/upload/<版本>/files` 的地址无法代理，响应里不再有上传地址。
- 客户端向网关地址发送数据时，网关按令牌找到这次上传，转给开始时的供应商和端点，用该供应商的凭据发送，查询参数换回供应商给出的那一份（其中的 `key`／`api_key` 去掉）。完成后登记文件并作废令牌；令牌未知、已失效、已用完，或请求所用的 Key 与开始时不同（本机 Key 与各访问 Key 互不通用），都返回 `400 RESOURCE_UNAVAILABLE`。
- 安全边界：令牌是随机 UUID（122 位随机），只在 URL 里出现；使用时仍需通过网关的本机 Key 或访问 Key 认证，并且只对开始上传的那把 Key 有效，令牌本身不能单独使用。供应商的上传地址可能本身就是凭据，网关不把它交给客户端，也不写入日志、用量或 `resources.json`。
- 修正：上传地址只保留一次 API 版本，供应商地址填到 `/v1beta` 时不再拼成 `/v1beta/upload/v1beta/files`。
- Antigravity 的计费标签 `labels` 只从对话请求中去掉，上传的文件内容原样转发。

## DSH 的文字识别、语音与文件

v0.60.0 起 DSH 网关转发 DeepSeek 的以下接口，各受对应的供应商能力控制（见“特殊接口能力”）：

| 接口 | 路径 | 能力 | 用量 |
| --- | --- | --- | --- |
| 文字识别（OCR） | `POST /v1/tools/ocr`（multipart） | OCR | 记为“文字识别”，按页 |
| 语音识别（ASR） | `POST /v1/tools/asr`（multipart） | 语音识别 | 记为“语音转写”，按秒 |
| 语音合成（TTS） | `POST /v1/tools/tts`（JSON） | 语音合成 | 记为“语音合成”，按字 |
| 文件 | `POST`／`GET /v1/files`，`GET`／`DELETE /v1/files/<file_id>`；根地址的 `/files…` 与 Anthropic 形式的 `/anthropic/v1/files…` 同样 | 文件 | 不记 |
| 文档解析 | 上传文件时 `purpose` 为 `text_recognition` 或 `rich_layout_recognition` | 文件 | 记为“文档解析”，按页 |

- **路径**：`/files…` 与 `/anthropic/v1/files…` 不在 `/v1` 下，共享监听只为 DSH 的令牌放行，其他平台访问返回 404。这几类请求不带模型，不经过 Flash／Pro 映射，也不受白名单限制；请求体原样转发，认证换成供应商 Key。上游地址与搜索、抓取相同：供应商地址去掉末尾的 `/anthropic` 与版本段后接 `/v1/tools/<接口>`、`/v1/files…`，Anthropic 形式的路径接成 `/anthropic/v1/files…`（供应商地址为 `https://api.deepseek.com/v1` 时即 `https://api.deepseek.com/v1/tools/ocr`、`https://api.deepseek.com/v1/files`、`https://api.deepseek.com/anthropic/v1/files`）。工具路径只接受 `POST`，其他方法和 WebSocket（包括 TTS 的流式输入 `wss://…/v1/tools/tts`）返回 503 `NO_PROVIDER`。
- **健康**：与搜索、抓取一样按“供应商＋操作”单独冷却和熔断，在模型健康里以 `ocr`、`asr`、`tts`、`document_parse` 显示，不影响同一供应商的对话。带能力需求的请求遇到 400、413、422 与业务 404 直接返回客户端（见“直接返回客户端的错误”）。

各接口的成功判定、计量与重发：

- **文字识别**：识别期间 DeepSeek 先发换行保活，网关收到就原样转给客户端，不等整段 JSON；一旦有字节交给客户端，本次请求不再换家。HTTP 200 但 JSON 带 `error` 记为失败。按最终响应的 `page_count` 计页，响应里的 `usage` Token 只作参考，不记入 Token、不计费。DeepSeek 收到文件后即使连接断开也会识别完并计费，所以已发出的识别请求不自动重发：没有等到响应头时返回 504 `FIRST_BYTE_TIMEOUT`，响应头到达前连接断开时返回 502 `NETWORK`（开了无尽模式也一样），中途断开以错误结束。
- **语音识别**：响应为 JSON `{request_id, text, duration_ms}`。HTTP 200 但 JSON 带 `error`、响应中断都记为失败；带 `error` 的响应按上游业务错误处理，与其他请求相同（交给客户端之前读到时，不再原样交出）。按 `duration_ms` 向上取整到秒计费；响应缺 `duration_ms` 时记为成功但未定价，不从上传的音频推算时长。没有等到结果时可重发，规则同搜索。
- **语音合成**：成功响应是二进制音频流（`audio/wav` 或 `audio/pcm`），网关逐块转发，不按 JSON 或 SSE 解析。HTTP 200 但 `Content-Type` 为 `application/json`（DSH 的语音插件同样把它当错误）、音频为空、传输中断都记为失败、不计费，已收到的内容照样交给客户端。计费字数在读取请求体时从 `text` 字段数出（汉字算 2，其他字符算 1），只保留字数，不保存文本；按请求原文计，`filter_markdown` 去掉的 Markdown 符号也计在内，可能略多于 DeepSeek 的计数。没有等到结果时可重发。本版只支持 `POST`，不支持 WebSocket 流式输入。
- **文档解析**：网关只读 multipart 表单开头的 `purpose` 字段判断是否为文档解析（DeepSeek 要求 `purpose` 在 `file` 之前），不读文件内容。DeepSeek 解析完才回答，期间不发送任何内容，请把“首字节”时限设得足以覆盖上传与解析时间（DeepSeek 的解析上限为 120 秒）。按响应里的 `page_count` 计页；DeepSeek 目前的文件对象不带页数，此时记为成功但未定价。解析请求禁止自动重发：没有等到响应头时返回 504 `FIRST_BYTE_TIMEOUT`，响应头到达前连接断开时返回 502 `NETWORK`，都不换家。DeepSeek 说明客户端断开后解析仍会完成、计费，文件出现在 `GET /files`；网关没有收到这次响应时，用量不计这笔费用，也登记不到这个文件的归属，经网关引用它会返回 400，需要重新上传，或直接在 DeepSeek 删除。

### DeepSeek 文件的归属

DeepSeek 的文件只存在于上传它的供应商那里，网关按“资源归属”的方式登记，保存在 DSH 网关的客户端数据目录的 `resources.json`（见[本地数据与恢复](data.md)）：

- **登记**：上传（含文档解析）成功后按响应里的 `id`（`file-api-…`）登记，到期时间取 `expires_at`（Unix 秒）；没有 `expires_at` 的文件在 DeepSeek 长期保留，登记保留 10 年，删除后移除。单项 `GET` 成功时按响应更新到期时间，`DELETE` 成功后删除登记。
- **固定到原供应商**：单项 `GET`／`DELETE`，以及 `POST /v1/chat/completions`（或 `/chat/completions`）请求体里 `messages[].content[]` 中 `type` 为 `file` 的 `file_id`，只发给登记的供应商。请求体按这个结构读取，不扫描其他内容。DSH 网关走 Chat Completions，Messages 与 Responses 的引用写法不识别。
- **不换家**：找不到登记、原供应商不可用、对“文件”设为不支持，或一个请求引用的文件分属不同供应商时，返回 `400 RESOURCE_UNAVAILABLE`，规则同 Gemini。列表 `GET /files` 发给队列中第一家具备“文件”能力的供应商，只列出那一家的文件。

### DSH 的语音插件

DSH 自带的语音识别（`dsh-speech-to-text-deepseek`）与语音合成（`dsh-text-to-speech-deepseek`）插件没有地址设置：它们先用 DSH 的 DeepSeek 账号登录、其次用 API Key 选择部署，向所选部署地址的根（DeepSeek 官方地址，或 DSH 的账号路由、`deepseek-official` 路由、`DEEPSEEK_BASE_URL` 指定的地址）发 `/v1/tools/asr`、`/v1/tools/tts`。要让它们改走 Vela，只能改写 DSH 的 `deepseek-official` 路由或 `DEEPSEEK_BASE_URL`，这会把 DSH 的原生对话、文件请求和账号令牌一并转到 Vela，所以 Vela 不改写这些设置，DSH 的语音输入与朗读默认不经网关。

经 Vela 的文字识别、语音识别、语音合成与文件接口，服务自行设置了地址的客户端：地址填 `http://127.0.0.1:<端口>/v1/tools/<ocr|asr|tts>` 或 `http://127.0.0.1:<端口>/v1/files`，用 DSH 网关的本机 Key 或访问 Key 认证（`Authorization: Bearer`）。

## 供应商模型白名单

在“编辑 API”弹窗的“白名单”分页选择不限模型或编辑非空白名单，在该分页直接保存。完整模型 ID 区分大小写，去除首尾空白及重复项，不支持通配符。可从供应商读取模型、搜索勾选，也可手动输入；读取失败不清除选择，刷新不会自动增删白名单。模型接口为填写的 `base_url` 后追加 `/models`，不猜测 `/v1`；查询使用已有 Key 和直连连接，10 秒超时、2 MB 上限、5 分钟缓存，凭据或地址变化后失效，不调用模型或消耗业务并发。

**白名单只在网关运行时生效，不写入 Codex 配置。** HTTP/SSE 从 JSON 或 multipart 读取模型，兼容 gzip、deflate、zstd，原始载荷不变。模型筛选先于健康、并发和排队；不匹配不计故障或重试，等待期间规则变更会重新检查。手动模式同样受限。已知响应游标固定原供应商，模型省略可继承已知上下文；没有可靠依据时只使用不限模型的供应商。没有匹配项返回 `400 MODEL_NOT_ALLOWED`，无法识别且没有不限供应商返回 `400 MODEL_UNDETERMINED`。明确的文件／模型等资源接口正常透传。

Responses WebSocket 每个 `response.create` 检查模型，连接建立后固定供应商；后续轮次可继承已确认模型，规则更新从下一轮生效。不匹配时以 `1008` 关闭，不向上游发送该轮内容。未知 WebSocket 协议只允许不限模型供应商，仍按整条连接占位。

## 并发与启动

主面板与快捷面板的并发和 RPM 按钮可分别调整上限，整数 `0–100000`，`0` 表示不限。RPM 按客户端与供应商隔离，采用滚动一分钟额度。有剩余额度且并发等条件允许时立即发送，不再要求相邻请求固定间隔；10 RPM 可以连续使用当前剩余的 10 次额度，用满后随最早请求到期逐笔恢复，不在自然分钟整点清零。只统计最近 60 秒窗口内的发送次数，并保留 1 秒边界余量；准入时即占用额度，尚未发送就结束的请求退还。真实上游尝试不因失败、429 或下游断开退还发送计数。

达到本地 RPM 后释放业务并发并固定当前供应商排队，不触发熔断或自行换商。RPM 等待可取消或停止，与排队等其他等待共用本轮等待预算；预算用尽仍未轮到时返回 429 和重试时间。界面使用数是发送次数，等待提示为“RPM 分钟额度已满”。上游返回明确 RPM 限制时由熔断冷却承担退避，有效 Retry-After 支持整数、小数及 HTTP 日期。发送账本只保存在内存中，重启网关后重新计数；重置熔断不清除 RPM 记录。队列开关直接加入／移出；拖动左侧手柄重新排序，列表顺序决定自动队列的 P1、P2，未入队项和“仅特殊请求”的供应商不占编号。键盘空格拾取、上下移动、空格确认、Escape 取消。排序与快捷调整不改变当前选择、路由模式或 Codex 文件；降低并发或 RPM 上限不终止已有请求。设置保存失败保留输入，其他窗口修改后需使用最新状态重试。

HTTP/SSE 从上游转发开始占用到响应结束，取消或失败自动释放；额度和模型查询不占业务名额。自动模式跳过满载供应商，优先分配给下一家；高优先级供应商恢复空闲后重新优先使用。满载不计入失败或重试。所有匹配候选满载、冷却或恢复探测中时，共用默认累计等待 300 秒、最多 100 个请求的 FIFO 队列；由状态通知、RPM／冷却的实际到期时间唤醒，重新检查规则与优先级；在途占用等候释放通知，不固定扫描。参数可在高级设置修改。队列满或容量超时返回 429 与 Retry-After: 5；冷却超时返回 503 PROVIDERS_COOLING_DOWN 和重试时间。模型不匹配、队列为空等确定性问题立即返回；已有上游尝试全部失败时保留最后一次上游错误。手动模式及已有响应游标绑定的请求仅等待对应供应商。Codex 已收到容量错误后的重试等待采用独立的容量等待时长，不消耗响应读取超时；与并发队列共用等待人数上限，取消或停止网关立即退出，等待结束后重新读取队列、白名单和健康状态。Codex 进入暂时容量保护后，普通准入时限不再提前终止容量等待，但仍受本轮共享等待与重试预算约束；暂时 429／容量错误等待至恢复、预算耗尽、取消、断开或停止网关。每次真实发送仍计入 RPM，全局等待人数和并发限制继续生效。明确余额耗尽、账号禁用等永久拒绝先尝试其他合格供应商，无替代时结束；`USAGE_LIMIT_EXCEEDED` 单独出现不算永久拒绝。无尽模式的请求不受等待人数上限限制，候选全部开启无尽模式时也不受排队时限约束（见“无尽模式”）。客户端自身超时仍会结束请求。

明确日／周／月额度耗尽优先于通用 403／429 和容量分类，立即排除本次逻辑请求中的供应商与凭据版本，尝试合格替代；无替代时保留错误并结束。已有可靠归属的线程遇临时容量限制继续等待原商。Anthropic 订阅限额通过 `anthropic-ratelimit-unified-*` 响应头识别：状态为 `rejected` 时归为用量限制，标注 5 小时或 7 天窗口，等待时间取对应重置时间戳。`USAGE_LIMIT_EXCEEDED` 缺少耗尽证据时，在释放业务并发后启动一次有界的只读额度核验；仅本轮新查询明确确认耗尽才允许尝试替代。查询总时限 10 秒，包含排队和接口探测；同供应商与凭据版本合并并发查询，连续触发至少间隔 10 秒并尊重额度接口 Retry-After。关闭周期刷新不关闭此次核验，也不等待显示币种接口。供应商自己关闭了“查询额度”时不做这次核验（见[面板、额度与系统控制](controls.md)的“Key 额度”）：按没有额度信息处理，继续原等待并在原供应商重试；响应本身已经明确余额或周期额度耗尽的，仍照上文立即尝试替代。地址在 `api.deepseek.com` 的供应商用 DeepSeek 的余额接口核验。

新查询有剩余、失败、不支持、超时或证据不足时继续原等待，查询耗时不再叠加一轮倒计时。钱包／适用订阅／当前 Key 的额度依据单独核验，精确原始数值不经过界面舍入；多套餐适用项不明、数据矛盾或仅钱包为零但可能使用订阅时保持未知。正余额不保证请求可用，旧缓存不能授权切换。取消、停止、重置或凭据变化终止对应等待及无人使用的查询；手动模式、响应游标和已输出内容的重放边界继续生效。

Responses WebSocket 按每轮 `response.create` 生成计数，空闲长连接不占业务名额。首轮读取后选路；后续轮次在发送前复核归属、接收策略和准入；原商本地并发满载且请求可安全跨商时，可重选后方连接。已发送的轮次不因此换商；等待超时以 1013 关闭，请客户端重连。通过协议处理识别轮次和压缩／分片，消息内容不重新序列化；Ping/Pong、关闭信息与背压保留。单条 Responses WebSocket 消息上限 64 MiB，最多额外缓存一轮生成；未知 WebSocket 路径继续使用通用隧道，并按连接计数。

设置中提供开机静默启动；启动恢复固定启用，依据各网关上次保存的启用意图执行。macOS 使用用户级 LaunchAgent，Windows 使用当前用户启动注册；仅在用户开启后注册。应用正常退出仍将配置写为当前供应商（没有可写回的供应商时还原启用前的连接），并保留上次开启意图；明确停用网关会清除该意图。下次启动检查客户端目录和受管配置指纹，先完成崩溃事务，再绑定端口并接管两字段；外部修改受控字段、端口占用或配置不满足当前连接方式时不覆盖现场，该客户端保持未启用。

启动恢复失败的原因只属于那一个客户端，记为它的恢复提示，不作为整个应用的错误：

- **主窗口**：只显示在该客户端的网关页内（页内错误条），不弹出全局提示；该网关之后成功启用（包括“仅为 pi 开启”和 DSH 接入）或停用即清除。它与网关自己的其他错误（如模型列表读取失败）互不覆盖：两者同时存在时各显示一条，其他错误出现或消失都不影响恢复提示。
- **快捷面板**（macOS 原生面板与其他平台的面板）：只在该客户端的分页里显示，8 秒后自动消失，同一条提示只显示一次，不需要手动关闭；其他客户端的分页不显示，没有显示任何平台时也不显示。横幅一次只显示一条：操作失败的提示和启动时属于整个应用的提示排在前面，恢复提示等它们消失后再显示，并从真正显示出来时起计 8 秒；显示途中被这类提示打断的，等横幅空出后重新显示满 8 秒。是否显示过按实例和客户端分别记录，切换实例再切回、或服务器断线重连后，同一条不会再显示一遍。
- **记录**：照常写入诊断日志；服务器版另打印到标准错误。连接服务器实例时显示的是该实例的恢复提示，v0.64.0 之前的实例没有这一项。
- **不在此列**：上次退出时未完成的配置事务（网关页的启用按钮变为“处理事务”的那种）是需要处理的持续状态，仍按网关自己的错误一直显示。启动时属于整个应用的提示（链接关联、远程控制、导入失败等）仍显示在全局位置，同样 8 秒后消失。

macOS 通过用户级 LaunchAgent 和系统的登录启动 Apple event 识别启动来源，兼容系统忽略旧登录项隐藏属性的情况；手动打开仍显示窗口。Windows 使用专用登录启动参数，重复的登录启动信号不弹出窗口。

切换应用、最小化（Cmd+M）、应用级隐藏（Cmd+H）、Dock 重新打开或托盘普通打开已存活窗口时保留当前页面、弹窗与内存草稿；点击主窗口关闭按钮或 Cmd+W 在确认未保存草稿后销毁主窗口 WebView 释放常驻内存，重开时回到默认账号页。明确导航或关窗离开未保存的表单时需要确认；取消或关闭清除草稿中的凭据。

## 断开等待与错误明细

Codex Responses WebSocket 在本轮首个事件前断开时，保留客户端连接，默认等待 300 秒后重连原供应商；可在网关高级设置调整为 1–86400 秒。已发出 response.created 或其他事件后不重放，避免重复输出；已绑定的模型与 previous_response_id 不改写。等待可取消，停止网关立即退出；并发释放，每次发送继续计入 RPM；普通传输错误使用最大重试次数，暂时容量错误使用独立等待轮次，全部等待均受本轮共享预算约束，更长的健康冷却仍生效。

已识别的正常下游关闭、连接 reset、BrokenPipe 和传输取消不再新增中断日志，包括流中关闭；用量详情保留具体原因和真实交付证据，不据此判断客户端主动取消。写超时、协议错误、未知 I/O 及原因不明的关闭仍保留诊断，明确取消指令和网关停止继续记录状态。上游终态已收到但未完整交给下游时显示“上游已结束，下游未完成交付”，保留真实 HTTP 状态、字节数和原始交付原因。日志只展示允许名单中的上游 reason 与本次额度核验结论，不记录余额金额或原始额度响应，也不回填历史原因。旧下游日志继续可读、可筛选，按原保留期结束。

日志将 HTTP 状态与 WebSocket 关闭码分开显示，记录有界、脱敏的上游 code/type/param/message、错误阶段和处理动作。模型错误不计入熔断；熔断详情关联真正的触发错误和阈值。恢复日志不再生成，旧恢复记录隐藏。

用量表按身份信息、Token、费用、性能四块区域共用列宽并居中，默认行高 64px，额外性能字段统一扩展。Token 固定两行、数字组内右对齐，精确与紧凑模式共用布局；正文及表格数值 13px、辅助标签 12px、标题及概览主数值 18px。长名称省略，完整内容通过悬浮、键盘聚焦和详情查看；窄窗口按区域重排，必要的横向滚动限定在请求表内。模型优先显示实际响应值，详情保留请求／响应／计价模型、可选 `upstreamModel` 和价格快照。缺少响应模型时按实际发送模型计价，历史费用快照保持原值。

`/v1/alpha/search` 与 `/alpha/search` 作为“网络搜索”计费：每次确认成功按 USD 0.01 乘用户成本倍率，不重复计算 Token 费用；失败或取消且未确认成功不补造费用，历史缺少可靠操作元数据时不猜测补算。

DSH 的 `/v1/tools/search` 与 `/v1/tools/fetch` 分别作为“网络搜索”“网页抓取”计费，单价按 DeepSeek 的规则为每千次成功请求 USD 0.75，即每次 USD 0.00075 乘用户成本倍率。只有成功且带回结果的请求计费：搜索的 `results` 非空、抓取的 `content` 非空；空结果、空正文和 204 记为成功但费用为 0，失败、超时或取消不计费。按次计费的单价由客户端和操作决定，写入价格快照的 `cost_per_request`；历史补价与实时结算使用同一单价，已有价格快照不重算。用量筛选里“网络搜索”不包含网页抓取，模型排行把两者都归在模型请求之外。

## 压缩识别与压缩后接管

真正的压缩操作进入上游执行后，改用独立的“压缩首字 / 秒”时限（高级设置，默认 400 秒，范围与首字节相同）：从请求派发起算，到模型开始产出为止；超时按 `FIRST_BYTE_TIMEOUT` 处理，沿用首字节超时的换商、无尽模式重试与禁止重放规则；响应流已开始向客户端转发时以超时错误结束本次请求。开始产出后不再使用响应静默和总等待预算截止，持续执行到完成。该时限只作用于 HTTP 请求。排队、连接建立保持现有时限；明确失败后回到等待／重试时，恢复原累计预算。携带压缩历史的普通生成不豁免。客户端断开和停止网关仍会退出并释放资源；长等待卡片显示“压缩中”和已用时间，不显示剩余截止，保留“重发”按钮，点击即丢弃本次执行并重新发送。分片进度不替代文本首字、终态成功或交付确认。

Codex 网关识别 `/responses/compact`、`/v1/responses/compact`、输入中的 `compaction_trigger` 和实际返回的压缩项。请求表按需标记“压缩”，按上游报告的 Token 计价；gzip 等传输编码不算上下文压缩。普通 JSON、SSE 和本机会话采用有界增量元数据解析，保留大响应末尾用量；支持 gzip、deflate、zstd 和 Brotli。协议已经完成后断开不会改记为取消；客户端仍连接时尾部继续转发，统计解析上限不截断响应。

Codex 每个供应商可独立设置“压缩后接管”和“新线程接管”，新供应商和缺失字段默认关闭，升级保留明确保存的独立值。两个开关关闭时按普通队列；开启后仅新接收对应类型。可靠首轮优先检查新线程接收方，再检查普通候选，不能绕过 RPM、并发或白名单。

已有线程默认维持原供应商，开关关闭不会解除归属。自动模式下，原商健康但本地并发满载时，只有未发送、历史结构已知且不含旧响应游标或供应商会话引用的请求，才可进入后方合格供应商的准入流程；模型白名单和接收策略继续生效。最终在调度锁内复核并发、RPM、队列及配置；原商恢复可用则优先原商，没有替代则等待。承接方成功完成并交付后才更新归属，旧并行请求不能覆盖新归属；失败和取消不迁移。原商 RPM 阻塞及上游临时容量／限流仍等待原商。压缩仍由原供应商处理（有供应商开启“接管压缩请求”时见“压缩、辅助与网络搜索请求接管”）；成功后下一条携带对应完整压缩窗口且不含旧 `previous_response_id` 的请求，才尝试排序更高、允许压缩后接管的供应商。没有合适目标时保留原供应商。HTTP 与 WebSocket 共用归属，所有请求仍受白名单、健康、并发和 RPM 约束。

原供应商仍在队列、但不支持当前请求的明确模型时，只让本次请求绕行到合格的普通供应商。绕行及其重试不改变线程归属，不领取或消耗压缩窗口；实际请求仍计入承接方的并发、RPM 和用量。后续主模型请求继续遵循原归属。请求详情显示“模型绕行，线程归属保持”；“最近使用”仍是跨线程最近成功请求的实际供应商，不代表某个线程的绑定状态。响应游标固定和 WebSocket 连接约束继续生效，绕行不新增接管通知。

绕行产生的响应游标继续固定到实际承接方，但不会因此获得修改线程归属的权限。WebSocket 绕行连接上的后续请求若不带响应游标，且应由仍可用的主归属供应商处理，会在发送前按现有错误通道拒绝，不在该连接上任意换商。

升级不会重写已有线程归属；旧线程继续按正常压缩接管规则处理。等待期间配置或归属变化使发送授权失效时，停止该次发送，新的请求使用当前规则重新判断。

线程归属优先读取 Codex 的 `thread-id`，兼容旧线程标识；缓存亲和性 `session-id` 不作为线程身份。预热请求不提前建立归属，真正生成时再按首轮结构与接管资格原子选择。多条初始化消息不会使有效的新线程被误判为续接。

WebSocket 只在轮次间更换上游，已输出内容不重放。新供应商不接受压缩上下文时，在未输出且允许重试的条件下回到原供应商，不把兼容性拒绝算作线路故障。没有可靠线程标识或仍依赖原响应游标时不跨商猜测；供应商被明确移除或确实故障时保留现有路由规则。不同供应商不一定共享缓存或压缩密文，无法保证每次接管都节省上游费用。

## 套餐与线程接管

ChatGPT 账号标签读取已有凭据中的套餐及工作区信息，不额外登录；缺少可靠信息显示“未识别”，凭据过期不会被当作套餐到期。供应商额度接口明确返回的套餐名称、周期和有效期在额度详情展示，与余额和 Key 配额分别处理。

Codex 供应商第二行可直接切换“压缩后”“新线程”。新供应商默认全关，按普通队列工作；开启后只新接收对应类型的线程，两项都开时接收任一种。进行中的归属保持不变，重试及故障转移同样检查接收资格。没有符合条件的供应商时返回 `NO_ELIGIBLE_PROVIDER`，已有上游尝试则保留其真实错误。

Claude 供应商第二行同样有“压缩后”“新线程”，含义与 Codex 相同，区别如下：

- **什么时候生效**：队列里所有 Claude 供应商的两个开关都关闭时，行为与此前完全一样——每个请求都从队列头开始选，对话不固定在某家。只要有一家开启任一开关，自动模式下的 Claude 对话就开始有归属：一个对话固定在承接它的供应商，直到被接管或该供应商不可用。手动模式不受影响。
- **对话的识别**：按 Claude Code 每个请求携带的 `x-claude-code-session-id` 请求头（只保存其摘要）。同一会话里的子代理请求与主对话同属一个对话；标记为辅助（`x-claude-code-request-class: auxiliary`）的请求不建立也不改变归属，跟随对话所在的供应商。没有这个请求头的请求不属于任何对话，只发给两个开关都关闭的供应商。
- **新线程**：`messages` 里还没有 `assistant` 消息（只有 `user`、`system`）的请求是对话的第一轮，优先交给开启“新线程”的供应商；第一次见到就已带有回答的对话（例如开启开关之前开始的、或 `--resume` 恢复的）按普通请求处理，不会被“新线程”供应商接走。
- **压缩后**：Messages 协议的请求不带压缩窗口标记，所以按位置判断——带 `x-claude-code-compaction` 的压缩请求成功并交付后，同一对话的下一个非辅助请求视为压缩后的请求，交给队列中排在原供应商之前、开启“压缩后”的供应商；它成功完成后对话归属改到那一家并通知“线程已接管”。压缩失败、没有合适的接收方或接收方失败时对话留在原处。压缩请求的识别依赖接管期间启用的提示头，启用后需要重新打开 Claude Code；提示头未生效时“压缩后”不会触发，“新线程”不受影响。
- **与 Codex 的差别**：已有归属的对话在原供应商限流或容量冷却时按 Claude 原有的换商规则处理，不像 Codex 那样留在原供应商等待；连接失败的同商重试、单供应商冷却保护同样沿用 Claude 原有规则。归属记录保存在 `~/.vela/claude/conversation-owners.json`，7 天未活动即过期；全部开关关闭后记录不再使用。
- 换到另一家供应商后，该对话在原供应商的提示缓存不再命中，第一轮会按未缓存计费。

## 接管容量

压缩接管会同时检查接收方并发、RPM、白名单、健康和队列，只主动尝试排在原供应商前方且开启压缩接管的接收方。没有更高优先级且静态资格符合的接收方时，不领取接管机会，继续由原商正常续写并在真实输出后消费旧窗口；临时满载或冷却仍按原有准入流程判断。原商移出队列后，仍可依据匹配的新鲜窗口评估当前队列的接收方，不能只按队列家数短路。健康冷却不清除线程归属。

未领取主动接管机会的匹配新鲜窗口仍保留压缩线程的故障转移资格；只有现有故障转移规则放行后，才会尝试后方合格接收方。已有线程的普通临时限流继续等待原商，明确额度拒绝不会因此失去合法替代。

本线程真实生成首次成功交给传输层后，旧窗口失效，包括 `response.created`、普通续写和接收方满载后由原商生成。预热、控制帧、资源请求、模型绕行及固定在其他供应商的旧游标请求不消费窗口。压缩操作本身不消费旧机会，成功终态和交付条件满足后才登记新窗口。

未输出即取消或失败会释放领取并保存，正常保存后重启仍可使用该机会；已经输出则不恢复，崩溃留下的未完成领取也不会复活。旧请求不能清除新代次的边界或覆盖新归属。原生 WebSocket 后续轮次读取账本当前归属，游标固定和模型绕行连接继续遵守原有限制。

详情和日志保留线程身份类别、边界状态、路由判定及关联尝试，不保存原始线程标识或请求内容。“正在尝试接管”与“线程已接管”分别表示领取中和归属已保存；保存失败作为错误显示，不发送接管成功通知。等待提示保持中性，不新增系统通知。

正常新线程、普通续写、首轮证据不足、成功模型绕行及缺少线程标识但正常成功的请求，在最终结算后静默无动作路由日志；用量中的路由判定与证据照常保留。正常的边界未观察、同归属窗口登记、无备选接收方的窗口消费也只保留用量详情。已识别下游关闭不会另增无动作路由失败；同次故障已独立记录时也省去重复路由。实际接管、归属变化、真实领取释放、备选接收方的明确限制及保存失败仍记录，标识冲突、解析失败、未知失败和未结算状态不因后续成功或关闭而丢失。用量详情的最终路由结果与请求时快照分开显示，需要保存的动作在回执成功后才确认。

日志仅在确有另一家合格供应商可尝试时显示“尝试下一家”，同商重试、容量等待和重新连接分别记录。单商或多商失败已经独立记录真实故障时，不再追加最终失败汇总；缺少独立记录时保留“请求未完成”兜底。历史事件不清理或回填，筛选与分页使用实际保存的记录。

并发只计正在请求的数量；线程空闲时不占名额，归属继续保留。

有供应商开启“接管网络搜索请求”时，Codex 搜索由搜索队列处理（见“压缩、辅助与网络搜索请求接管”）；没有时按本段处理。带可靠线程标识、已有归属的网络搜索跟随当前供应商；搜索接口按资源请求处理，不因生成模型白名单而被当作模型绕行。独立搜索也识别 `x-codex-turn-metadata` 中明确的 `thread_id`，与独立线程头同时存在时必须一致；正文中的会话级 `id` 不作为线程归属依据。搜索不建立或改变线程归属、不领取或消费压缩窗口，仍按实际请求占用并发和 RPM；同线程同时发出的生成与搜索分别计数。合法故障转移只影响本次搜索。没有可靠归属、标识冲突或元数据损坏时，继续按原有普通候选处理。

“白名单”分页只管理模型限制。用量列表按结束时间排列并显示到秒，详情同时给出开始、发送、协议终态和本地结束时间；上游按数据库 ID 排序时，并发记录的顺序仍可能不同。断开诊断分别记录上游读取、交给 HTTP／WS 层、连接累计 socket 写出，以及有序的 EOF／RST、读写失败、响应体取消和网关停止事件。连接计数可能包含复用请求，不代表单个请求或客户端实际接收；上游终态与下游交付异常独立保留，不根据 HTTP 200 或上游计费判定交付成功，缺少终态证据时保留未知。

同一供应商内，模型限流和模型执行错误分别冷却；明确的全局认证、共享余额或连接错误才影响整家线路。压缩接管只在本次有效窗口后的首条请求尝试，原供应商已经输出后等待下一次压缩。请求表使用结束时间，与上游数据库的入库顺序不一定逐条相同。

传输故障只在尚未收到任何响应数据时允许安全重试。首字节超时还必须能证明请求尚未交给传输层；已经发送、可能发送或无法确认时，按超时结束，不向原供应商或其他供应商重放。HTTP 已收到 200 响应头时保留状态并中止未完成的响应体，不伪造完整响应。请求详情保留 `FIRST_BYTE_TIMEOUT` 和禁止重放的退出依据。不完整的 HTTP 响应前缀或 WebSocket 数据帧也视为已开始响应，不能因首个完整事件尚未解析而重放；明确、完整的首事件拒绝仍使用现有换商规则。端点归属先持久化后更新内存，写盘失败不发送请求，重试保留同一待提交归属。


## 模型列表与来源

高级设置展开“模型列表”后读取本地目录。按在队供应商顺序取白名单或有效缓存，再追加手动项并去重。启动后对未尝试且空缓存的供应商补拉一次，每批并发两家；失败保留结果与原因，后续点击刷新重试。修改地址或凭据后的旧缓存不进入并集。面板支持全部／单家刷新、models.dev 刷新、搜索添加、直接输入模型 ID、移除手动项和指定／取消来源。每行的“编辑参数”可手动填写上下文和推理档位（空格或逗号分隔的小写档位名，如 `low medium high xhigh max`），留空的一项沿用自动识别值，“恢复默认”清除手动值；手动值保存在本地 `model-list.json`，显示在列表中，并在接管模型列表时写入 Codex 目录的 `context_window` 与推理档位、Grok 模型表的 `context_window`；pi 的“编辑参数”另有“输出上限”“图片输入”，与上下文一起写入 `vela` 节点。手动项没有供应商声明支持时提示未知，路由规则保持原样。

搜索按来源分别显示，最多 50 条。显式来源优先，其次唯一 canonical 首方和唯一首方候选；有歧义时元数据和参考价格保持未知。参考价格按 fixed → Wei-Shaw/sub2api → models.dev，单位为美元／百万 Token，不乘倍率。来源指定按客户端隔离，仅影响列表、同步元数据与价格参考，历史费用快照不变。

Codex 面板除“编辑参数”外只读。Codex 目录的推理档位取供应商目录条目与列表所示档位的并集（可识别 `minimal`／`low`／`medium`／`high`／`xhigh`／`max`／`ultra`），手动填写时完全以手动值为准；档位在列表、编辑框和写入 Codex 的目录中一律按 `none`／`minimal`／`low`／`medium`／`high`／`xhigh`／`max`／`ultra` 由小到大排列，无法识别的档位排在最后；上下文按手动值、供应商目录、models.dev 的顺序取值。开启“接管模型列表”后 Codex 与 Grok 的选择器使用这份列表（见上文“接管模型列表”），其他客户端带 `client_version` 的请求继续透传。Claude 模型发现需用户设置对应环境变量。DSH 只在明确导入并接入或同步时写入列表，并固定使用 Chat Completions `/v1` 入口。

Codex 连接失败与 5xx 共用同商短重试：连接拒绝、建连超时、TLS 握手失败、响应头到达前的连接关闭／重置及 WebSocket 握手连接失败，在当前归属供应商先等待 1 秒、2 秒重试，之后按原故障转移规则处理。“断网探测与暂存”开启时，其中连接拒绝、建连超时、TLS 握手失败和 WebSocket 握手超时在每次短重试前先探测网络：网络通则照常重试；判定不通后有其他可用供应商就直接换商，没有则暂存到网络恢复再立即重发。首次准入建立的归属也适用，连接失败共用现有 5xx 连续失败阈值，重试仍受总预算、RPM、取消和停止约束；网关回环及首字节超时和响应开始后的重放边界保持。不能重发的请求（对话、计数、alpha search 等以外的 `POST`，如图片生成、上传、新建缓存）在响应头到达前连接关闭／重置时，无法确认上游是否已收到，不在原供应商重试、不换家，开了无尽模式也一样，返回 502 `NETWORK`“上游连接中断，请求可能已开始处理，未自动重放”；只有确认请求还没发出（连接未建立、TLS 握手失败）时才照上文重试或换家。


## 上游错误识别范围

内置分类按报错本身的状态码、响应头和正文判断，覆盖四类来源：

- **Wei-Shaw/sub2api**：自身的认证、订阅与余额、并发与排队、账号池（没有可用账号、账号都在限流或冷却）、模型不支持或未定价、内容审查等拒绝，以及它转述上游账号故障的 `upstream_error`。
- **QuantumNous/new-api**：令牌与用户额度、预扣费失败、渠道不可用、模型未配置价格、敏感词拦截、分组与 IP 限制等；它在消息末尾追加的请求 ID 不影响匹配。
- **平台官方**：Anthropic、OpenAI、ChatGPT Codex 后端、Gemini、xAI、DeepSeek，以及 Azure、OpenRouter、Kimi、智谱、火山方舟、硅基流动的错误类型与代码，含 Anthropic 订阅窗口响应头、Codex 工作区额度响应头 `x-codex-rate-limit-reached-type` 和 Gemini 的配额明细。
- **Cloudflare 与反向代理**：Cloudflare 的纯文本 `error code: NNNN`、浏览器错误页和 problem+json，以及 nginx、OpenResty、Tengine、Envoy、Kong、Traefik、APISIX、HAProxy、Caddy 的默认错误页。Cloudflare 的封禁类代码（1005–1010、1012、1020、1106）按权限拒绝处理，限流类代码（1015、1027、1200）交给状态码和正文判断，其余 5xx 与 1xxx 按服务故障处理。

每条报错归入六种处理之一：

| 处理 | 含义 |
| --- | --- |
| 长冷却 | 余额、计费、认证、账号或权限问题，需要有人处理：本次换商或返回原因，供应商进入冷却 |
| 限流／容量 | 限流、并发或容量不足：等待后重试，不计故障熔断 |
| 模型 | 只是该模型在这家供应商不可用：隔离该模型，供应商的其他模型不受影响 |
| 返回客户端 | 请求本身被拒（参数、请求过大、安全拒绝等）：原样返回，不重试、不换商 |
| 服务故障 | 上游或线路故障：有限重试并计入熔断 |
| 成功 | 不是错误，按成功交付 |

同一响应里，具体的代码、消息、额度明细和自定义规则优先于只说“上游失败”“请求错误”的外层包装；包装之外没有更多信息时按状态码处理。SSE 流里不带 `data:` 前缀的裸 JSON 错误与普通错误帧同样识别。无尽模式、风控代码和自定义规则在这一分类之上再决定重试方式。

仓库里的 `src-tauri/src/gateway/fixtures/upstream_errors.jsonl` 收录 714 条这样的响应（sub2api 278、官方 196、new-api 150、Cloudflare 与代理 90），每条记下状态码、响应头、正文和当前得到的分类与处理，测试用实际的解析与决策代码逐条核对，分类规则的任何改动都会在这里显示出来。

以下形态目前不识别，按原样交给客户端，语料中标为缺口：

- 3xx 重定向；
- 成功状态码下的 HTML 页面或空正文；
- 成功响应里的 `choices[].error`；
- 只在响应头里显示限流、正文是代理默认 503 页的响应（按服务故障处理）。

## 自定义匹配

上游日志详情的“加入故障规则”使用该日志的平台，预填脱敏上游错误码；也可改为关键词字面包含，再选择已有类别。规则值只要求非空且不超过长度上限。保存后可在“故障策略”的自定义规则中编辑或删除，不支持正则或自定义处理动作。

明确内置代码、结构化详情、限额头和具体错误消息优先；自定义精确码优先于自定义关键词，仅补全未知或模糊分类，随后使用模糊封套及状态码兜底。多个命中规则指向不同类别时保留原分类，日志详情显示冲突。成功正文不参与匹配；每个请求或 WebSocket 轮次固定自己的规则快照。规则按平台保存，旧配置默认空规则；规则操作只更新规则，版本冲突或保存失败保留输入供重试。


日志页默认显示“上游报错”，其余标签依次为“网关内部”“Claude Code”“Antigravity”“pi”；所选实例早于 v0.60.0 时没有“pi”标签，正停在该标签时切回“上游报错”。真实上游错误响应归上游；连接、超时、熔断、换商、路由和配置等归内部，即使携带上游原因也不改变来源。历史记录根据已有证据分类，无法确认的归内部，不迁移日志文件。按来源过滤后计算数量及分页；从网关打开指定日志会自动选择对应标签。仅上游日志提供“加入故障规则”。

“Claude Code”与“Antigravity”是外部来源：前者读取 Claude Code 会话文件里标记为 API 报错的行（近 7 天内修改的全部会话文件，按增量游标读取），后者读取 Antigravity App 与 CLI（`agy`）的本机记录：App 的会话步骤文件和日志目录，以及 `agy` 的 `~/.gemini/antigravity-cli/brain/<会话 ID>/.system_generated/logs/transcript_full.jsonl` 与 `~/.gemini/antigravity-cli/log/`。两边同记在“Antigravity”下；只取模型调用失败的步骤（`agy` 的“API error”“stream reading error”等）和日志里的限流、认证、超时与 5xx 行，工具调用失败（文件不存在、权限检查等）不列入。两者只读，不经过网关，不参与熔断和通知，也不提供筛选与“加入故障规则”；停留在对应标签时每 5 秒刷新。Claude Code 报错按会话文件的结构化字段归为限流、认证、请求中断、网络或上游服务，保留状态码、错误类别与消息，没有模型信息；错误类别说不清限流种类时参考 API 错误码（`apiError`），如额度用尽的 `usage_limit_reached` 归为“用量限制，额度状态待核验”。“清空全部日志”作用于全部来源；清空时间与当时源文件的读取边界保存在现有日志文件头，重启或源文件追加后不重新导入已清空记录，原始外部文件保持不变。

“pi”同样是外部来源，读取 pi 会话文件（目录与“用量”相同，近 7 天内修改的文件）里 `stopReason` 为 `error` 的助手消息，只取 provider、模型、状态码、错误类别与错误消息，不读对话内容。状态码与错误码的取法见[用量](usage.md)的“成功率”；分类沿用网关对上游错误的规则，Google AI Ultra 的月度额度用尽按额度耗尽归为上游服务错误，限流归限流，连不上与超时归网络。详情列出 pi 供应商与线路（直连、经 Vela 或经 Vela 接入某个平台），经 Vela 的失败网关另有记录。pi 自动重试过的失败标为“pi 已自动重试”（警告）：要看到 pi 撤回这次失败之后接着发出的那次请求才这样标，只有撤回标记仍是错误；重试晚于错误读到时，已列出的记录随之更新。

用量概览、排名与请求明细固定使用去重统计，不提供来源选择或计价模型筛选。数据来源管理、定价编辑和历史数据保留，Grok 独立轮次不加入常规请求总数。

HTTP 200 的 JSON／SSE 业务失败使用同一错误分类。SSE 初始化与心跳仍处于检查阶段，直到有效业务输出或明确终态；原生 WebSocket 同样保留这一边界。可恢复错误在现有累计预算内重试、等待或安全换商，耗尽后返回明确错误。已输出的内容不重放，输出后的真实失败继续保留。

`upstream_stream_read_error` 和 `upstream_http2_stream_error` 明确归入服务故障。HTTP 首批缓冲若同时包含生成内容与明确服务失败，且尚未交付客户端，仍可按现有预算及归属规则内部重试，失败尝试的内容不会混入下一次响应。保持实时流式，客户端已收到内容后出现的中断不重放。
