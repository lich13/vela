# 本地数据与恢复

v0.25.14 新增模型目录缓存：各客户端数据目录的 `provider-models.json` 保存供应商 ID、配置版本、模型 ID、查询时间、缓存状态和脱敏错误；每个供应商最多 4,096 个模型，模型 ID 最长 256 字节，文件最多 2 MiB。删除供应商会删除对应缓存项，损坏文件不会被失败刷新覆盖。定价目录旁的 `models-dev-index.json` 只保存裁剪后的 models.dev 公共元数据，下载上限 16 MiB，缓存上限 4 MiB；除首次缺少缓存和手动刷新外，后台每 6 小时刷新一次，出现未定价记录后满 1 小时再试一次，内容有变化才重写文件，失败保留原文件。

Codex 数据目录的 `codex-models.json` 是“接管模型列表”选用“官方最新列表”时下载的 openai/codex 模型目录原文，上限 8 MiB，文件修改时间即上次下载时间（界面显示的“最近更新”）；不含地址或凭据，可随时删除，下次同步时重新下载。

各客户端新增 `model-list.json`，只保存手动模型、来源指定和一次性回填记录，文件上限 256 KiB、手动项最多 200 条；不含地址或凭据。损坏会提示错误，但不阻断正常网关转发。

DSH 目录使用 profile 原有的 `cordis.patch.yml`、`.env` 和 `.credentials.yaml`；多文件写入不落盘事务记录：某个文件写入失败时在进程内还原本项已写入的文件并报错，遇外部修改保持原样；写入中途进程被结束时，下次启动或停用按文件现状与已存快照比对后收尾（见[账号与客户端配置](clients.md)的“DeepSeek Harness”）；兼容旧版单 profile 快照。profile 配置快照独立保存，共享凭据只保留首次接入前的快照。配置编辑的 `dsh-previous` 按文件保留一份私有原文备份，不将备份中的凭据放入状态、模型文件或错误。凭据文件沿用现有私有权限保护，恢复只修改受管行并保留未知字段。用量数据库不为此新增 SQL 计量列、固定字典或历史费用重算；推理、速度和解析依据保存在现有诊断体中，冷详情和重启读取继续保留。

`gateway-listener.json` 保存各客户端共用的端口及格式版本（v2）。Grok 明确导入不落盘事务记录：TOML、可选 `endpoint.env` 与供应商库任一写入失败时，在进程内还原已写入的文件并报错重试，遇外部修改保持原样。

`instances.json` 保存服务器实例列表和当前选中的实例：每台服务器的名称、SSH 主机别名、备用别名和是否使用 sudo，不含密码、密钥或主机指纹（这些由 `~/.ssh` 管理）。文件不存在时只有本机。

Windows 卸载时勾选“删除应用数据”，卸载程序先运行 `Vela.exe --vela-uninstall-cleanup`：不开窗口，把仍被接管的 Codex／Claude Code／Grok Build／DSH 配置按恢复记录还原，移除 pi `models.json` 里的 `vela` 与 `vela-*` 节点并还原默认模型与 pi-web-access 的 `web-search.json`（被外部改过的保留），并移除 PowerShell profile 里的 `agy` 函数；全部成功后才删除 `~\.vela`。还原失败时保留 `~\.vela` 并提示重新安装后停用网关再卸载。不勾选或升级安装时不运行这一步，数据保留。

数据目录统一位于 `~/.vela`（权限 `0700`）。`accounts.json` 保存完整账号，`previous-auth.json`、`previous-config.toml`、`claude/previous-settings.json` 各保留一份最近写入前的文件。`quick.json` 保存主窗口的大小与位置（`mainWindow`）、快捷面板固定状态、各实例未启用的平台（`hiddenClientsByInstance`，以实例标识为键，本机为 `local`）与 `selectedClient`；`hiddenClients` 是 v0.56.0 之前的全局清单，没有单独设置过的实例沿用它，新版不再写入。旧设置默认显示全部平台；文件损坏时原文件改名为 `quick.json.corrupt`，按默认设置继续。`gateway.json` 保存 Codex 状态，`claude/gateway.json` 保存 Claude 状态，`grok/gateway.json` 保存 Grok 状态（供应商、并发、RPM、模型白名单、访问令牌和恢复意图）；供应商条目同时保存无尽模式的开关、三个重试间隔、限流静默、风控代码和动态强度，以及 v0.60.0 起对各特殊接口能力的设置（`abilities`，只写入“支持”“不支持”，“自动”不写；旧版忽略该项，由旧版改写该文件后丢失；读到本版不认识的能力或取值时略过）；“自动”下学习到的“不支持”只在内存中按供应商 ID 与版本保留 24 小时，编辑该供应商的能力、改变其版本或删除时清除；供应商带 `keyFrom: "dsh"` 时使用 DSH 当时的官方 Key，文件里没有 Token，Key 只在内存中（见[客户端网关](gateway.md)的“使用 DSH 的 Key”）；Claude 供应商的模型映射，以及 Codex 与 Claude 供应商的压缩／辅助请求接管设置（开关、模型、思考强度），按供应商 ID 保存在各自的 `gateway.json`，删除供应商时一并移除；各客户端发放的访问 Key 以 `entryKeys` 保存在各自的 `gateway.json`（标识、名称和 Key 本身），v0.43.0 及更早版本不识别这一项，由旧版改写该文件后丢失；pi 接入某个平台时，该平台为 pi 发放的 Key 另有 `origin`（值为 `pi`），只随接入建立和撤回，不能在 Key 列表里改名或删除；各客户端目录内的 `gateway-recovery.json` 保存版本化的连接事务与停止目标；普通 API 模式写入两文件时不另存恢复现场，失败即在进程内还原。61 秒 RPM 滑动窗口仅在内存中维护；`endpoint-owners.json` 持久化保存 7 天端点归属钉选。v0.60.0 起各客户端目录另有 `resources.json`，记录经网关建立的 Gemini 文件与缓存、DSH 上传的 DeepSeek 文件的归属：每条为资源类型（`gemini_file`／`gemini_cache`／`deepseek_file`）、资源名称（`files/<id>`、`cachedContents/<id>`、`file-api-<id>`）、供应商 ID、建立时所用端点地址的 SHA-256 摘要和到期时间（Unix 毫秒；DeepSeek 文件没有到期时间时记为 10 年后），不含地址、凭据或文件内容；到期的条目在读取和下次写入时丢弃，最多 8192 条（超出时先丢最早到期的），删除供应商时一并删除其条目；文件损坏或版本不符时按空表重新开始，已建立的资源需重新上传。进行中的上传（供应商给出的上传地址）只在内存中保留，最长 24 小时，不写盘（见[客户端网关](gateway.md)的“资源归属”）。供应商 Token 仅用于其上游认证；凭据不写日志、不返回到列表或事件。`gateway.json` 的 `settings` 缺少字段时按默认值读取；JSON 语法或字段类型有误时提示“网关存储无法读取，请保留原文件”，不改写原文件。文件采用当前用户权限，**未加密**，应像原 `auth.json` 一样保护。

用量保存在 `~/.vela/usage/usage.sqlite`（当前保护号 v17：v0.43.0 升至 v14，v0.44.0 补访问 Key 列，v0.49.0 升至 v15 统一成功率口径，v0.59.0 升至 v16 为网页抓取重建请求表视图、不改写记录，v0.60.0 升至 v17 为图片生成、向量嵌入、文字识别、语音转写、语音合成、文档解析六种请求类型重建同两个视图、不改写记录，每次尝试的服务端工具计数（`toolUse`，含上游自报费用）随诊断字段打包保存、订阅账号标记（`subscription`）随尝试形状保存；v0.50.0 启用只读连接池、非有效来源部分索引与分批释放写锁归档；v0.51.0 在保持 v15 格式兼容的基础上将明细尝试的定价基线去重至 `price_bases`、以 `storage_dirty` 解耦日常诊断打包与整库 `VACUUM`，不另留备份，更早版本拒绝打开高版本文件并保留原样）。后台精简全部完成后按增量空闲页回收空间，仅历史无 `auto_vacuum` 旧库或显式重整时执行整库 `VACUUM`（需要约两倍于数据库大小的可用空间，不足时延后）。库旁的 `usage.sqlite-wal` 超过 8 MiB（服务器版 2 MiB）时由维护写回主库并截短，平时由 SQLite 自行处理。写不进数据库的单条记录留在 `~/.vela/usage/pending/<记录 ID>.bad`，不再重试；同目录的 `.json` 是数据库忙或磁盘已满时等待补写的，恢复后自动写入（见[用量](usage.md)的“计量与请求表”）。错误原文附件集中在 `~/.vela/diagnostic-errors.sqlite`（启用 `auto_vacuum = INCREMENTAL`、按批共享写事务并在删除过期附件后增量缩盘；超 2 MiB 的捕获先溢写至 `~/.vela` 私有临时文件再无损压缩入库，读取时流式解码，不落公用 `/tmp`、不截断原文）；旧版的 `diagnostic-errors/` 目录在启动时逐批移入并删除原文件，移空后删除目录。

损坏的用量设置保留原文件，并在同一私有目录保存按内容摘要去重的备份，通过已有错误通道反馈；正常设置和数据格式保持兼容。启动清理只处理客户端私有目录内可确认归属的遗留请求暂存文件，恢复事务不按年龄删除。

## Claude 账号与官方额度

`claude-accounts.json`（0600，未加密）是 Claude 账号库：每个账号的名称、账号与组织标识、邮箱、随账号走的登录凭据、Claude Code 记录的账号资料（`oauthAccount` 的快照）和更新时间，另有当前账号标记、各账号成为当前登录的时间记录、已删除账号的登录摘要，以及一次切换还没有写进 `.claude.json` 的账号。它由终端 `/login` 后的自动收录和导入写入；界面与事件只得到名称、邮箱、组织、套餐和状态。

Vela 写入 Claude Code 自己的文件只在账号切换时：登录凭据（macOS 钥匙串项目或 `.credentials.json`）里随账号走的键，以及 `.claude.json` 的 `oauthAccount` 与随账号走的缓存键，其余内容不动（见[账号与客户端配置](clients.md)的“Claude 账号”）。切换期间会在 Claude Code 的配置目录旁短暂出现它自己也使用的锁目录：配置目录下的 `.oauth_refresh.lock`、`.storage-write.lock`，以及与配置目录、`.claude.json` 同名加 `.lock` 的目录；切换结束即移除，只移除自己建立的。服务以 root 代管其他用户目录时，写入的文件和锁目录沿用该目录的属主，不经过符号链接。

官方额度的读取结果保存在用量数据库的 metadata 中，不新增文件：`claude_quota:<账号键>` 是上次成功读取的各周期（已用比例、起止）、来源拆分和超额用量，账号只存遮蔽后的邮箱；`claude_quota_refreshed:<账号键>` 是那次读取的时间；`claude_subscription:<账号键>` 是见过的订阅建立时间。账号键是账号与组织标识的摘要前 16 位，记录里没有凭据、完整邮箱或账号标识。删除账号不清除这些记录。

## pi

`~/.vela/pi/` 是 pi 网关的数据目录，结构与其他客户端相同：`gateway.json` 保存供应商、队列、并发、RPM、白名单、访问 Key 和恢复意图，另以 `pi` 一项记录网关写进 pi 文件的内容（pi 目录、上次写入的 `vela` 与各 `vela-<平台>` 节点，含节点里的 `apiKey`，即 pi 网关的本机令牌或被接入平台发放的访问 Key；`models.json` 是否由网关创建、所选默认模型（所在节点与模型 ID）及写入前 `defaultProvider`／`defaultModel` 的原值、是否追加过 `vela/*`），以及写到一半的变更（两个文件写入前后的版本摘要和要做的修改），用于启动时收尾，不保存文件全文；`piLinks` 记录接入：`on` 是当前开启的接入（平台与所用访问 Key 的 ID），`issued` 是历次为接入发放的 Key（平台、Key ID、发放时间），接入关闭、Key 撤回后也永久保留，用于把用这些 Key 记下的网关记录认作 pi 的请求，并与 pi 会话里的同一请求去重，其中只有 ID，没有 Key 本身；`piWeb` 记录“pi 网络搜索走 Vela”：`on` 为开关，`models` 为各搜索源（`deepseek`／`openai`／`xai`／`gemini`）所选的搜索模型，开关关闭后仍保留；`pi` 一项的 `web` 记录写进 pi-web-access `web-search.json` 的内容：文件路径、文件是否由网关创建、每个写入的键写入前的原文与写入值（写入值含被接入平台为 pi 发放的访问 Key），还原后清空，同样不保存文件全文；模型目录缓存、`model-list.json` 与其他客户端相同；`conversation-owners.json` 保存“新线程”的对话归属（会话与协议的摘要、供应商 ID、时间），7 天未活动即过期。配置页编辑 pi 的 `settings.json`、`models.json` 前，上一版内容私有备份到同一目录的 `previous-settings.json`、`previous-models.json`，供“恢复上次配置”使用。

`pi-accounts.json`（0600，未加密）是 pi 账号库：按 provider 保存每个账号的名称、邮箱、套餐、身份摘要、完整登录凭据（`auth.json` 里该 provider 那一项的原文）、续期判断不确定时保留的上一份登录和更新时间，另有每个 provider 的当前账号与各账号成为当前登录的时间记录。它由 pi `/login` 后的自动收录和导入写入，不收录 `vela` 登录；界面与事件只得到名称、邮箱、套餐、类型和状态。版本高于本版的账号库拒绝读取并提示更新 Vela，无法解析时保留原文件并报错。

Vela 写入 pi 自己的文件只有三处：网关写 `models.json` 的 `providers.vela` 节点、用户开启接入的各 `vela-<平台>` 节点（`vela-codex`、`vela-claude`、`vela-agy`、`vela-grok`、`vela-dsh`）和（勾选时）`settings.json` 的默认模型，账号切换写 `auth.json` 里所选 provider 那一项；配置页保存用户在 `settings.json`、`models.json` 里的改动。写 `settings.json` 时取 pi 的 `settings.json.lock`，写 `auth.json` 时取 `auth.json.lock`，这两个锁目录由 pi 与 Vela 共用，只移除自己建立的。

pi 官方额度的上次读取结果保存在用量数据库的 metadata 中：`pi_quota:<账号键>` 是 Anthropic 登录上次读到的各周期（已用比例、起止和判定的重置时刻），`pi_quota_refreshed:<账号键>` 是那次读取的时间；账号键是 pi 账号库里的账号 ID，Vela 没有保存这份登录时为 `pi:<provider>`。只用于识别提前重置，没有凭据或邮箱。`pi_allowance:<provider>` 是会话里最近一次记下 provider 套餐额度用尽的时间和它给出的重置时间（目前只有 Google AI Ultra），用于额度卡的“额度已用尽”。pi 会话的同步游标与其他会话来源一样保存在用量数据库，只含文件身份与路径摘要，以及等待确认是否重试的那条失败记录（用量字段与条目 ID，没有对话内容）。

## 模型检测数据

`provider-tests.json` 使用 schema 3，保存全局测试文案、Codex、Claude Code、Grok Build、DSH 与 pi 各自的采样组数与判定模式，以及按客户端和供应商隔离的设置、计时、降智标记、模型缓存和上次手动连接测试／指纹检测所选的模型（旧文件缺少该字段时视为未选）。历史检测结果不重算。失败的任务另存 HTTP 状态码与错误分类；任务记录最多保留 1000 个已结束的任务，未结束的任务不丢；新任务的汇总与逐组报告只保存排名前 5 的候选（即界面显示的 5 名）。文件上限 32 MiB，写入（含启动时把未结束任务标为中断）会超限时，从最早的已结束任务丢起，直到放得下。v0.63.0 起不再另存自动检测的历史副本（`history`，与任务记录重复），旧文件里的这一项读取时忽略、下次写入时消失。排程器每轮检测时，删除 Codex、Claude Code、Grok Build、DSH 与 pi 下已不存在的供应商的设置、计时、所选模型、降智标记、模型缓存与已结束任务；全部检测停用时不清理。任务与重试固定创建时的资源版本、挑战与请求身份。v0.64.0 起不再有 ModelTrace：旧文件里的检测源、它的组数与题库读取时忽略、下次写入时消失，历史任务与平台设置保留，独立的 `modeltrace-bank.json` 在启动时删除。LM Detector 公开资源使用独立的 `lm-detector.json.gz` 包保存，手动更新整体校验后原子替换；运行中的任务继续使用已加载资源，空闲时释放内存题库并在重试时按需重读。包内记下上游在该提交为这份数据评分所用的算法文件清单与 SDK 版本，重启后据此显示“与上游一致”或“兼容模式”。该包损坏、本版读不了（数据格式不符）或比内置库旧时，加载时直接删除并改用内置库，不留副本，之后可再次“一键更新”；上游算法文件与本版固定的不同不算读不了，照常使用并标为兼容模式。“恢复内置”同样删除该包，并清空已保存的检查时间与更新结果。

LM Detector 的 `lmBank` 更新元数据保存在同一文件中：检查时间、实际更新时间使用毫秒时间戳，记录“已是最新／已更新／失败”和脱敏错误；旧文件缺少这些字段时保持未知。同版本且当前资源有效时只检查提交版本。检查失败保留资源与实际更新时间，状态保存失败明确报错。新任务报告与降智标记可带汇总／低家族混用依据和从 1 开始的证据组号，旧记录不补算。

## Antigravity app 与 CLI

配置编辑器管理原生 `config/config.json`，保留未知字段并以文件摘要检查外部修改。账号库 `antigravity-accounts.json` 只保存 OAuth 账号（名称、邮箱、登录凭据和更新时间）、当前账号标记、账号激活时间记录和已删除账号的登录摘要，沿用私有权限。切换账号只写回所选账号的 OAuth 登录，失败恢复原登录与账号库；不读写 App 的 `~/.antigravity/settings.json`，也不另建状态文件。

启动时在首次读取账号库之前，检查其中是否还有旧版本留下的内容：非 OAuth 条目（Google Cloud ADC、Vertex API Key）和 `gateway` 接管记录。有则丢弃这些内容并改写账号库，OAuth 账号、当前账号标记与激活时间记录保留；没有则文件保持原样，账号库无法解析时同样不改写。带有接管记录时，若 App 的 `~/.antigravity/settings.json` 中 `gateway` 仍是 Vela 当时写入的受管值（已启用、指向当时的回环地址并带当时的本地令牌），把 `gateway` 与 `models` 两个键还原为接管前的值，接管前没有该文件且还原后为空则删除文件；该文件已被改动、不是 JSON 或不存在时完全不触碰。还原或改写失败时账号库保持原样，下次启动重试。这一步不改动 `~/.config/gcloud`、`~/.config/agswitch`、`config/config.json` 的 `enableAdc`、钥匙串和令牌文件：旧版停用 ADC 时改名的 `application_default_credentials.json.disabled` 保持原名，`enableAdc` 保持原值。

用量复用现有数据库、增量游标与去重凭据；本地采集接口仅执行只读查询，不保存消息正文或认证头。Antigravity 2.33.0 起，Vela 只读 `~/.gemini/antigravity/daemon/` 下的 `hub_*.json` 与 `ls_*.json`（按修改时间取最近 64 个，每个最多 8192 字节）取得实例端口和本机接口令牌，探测通过后用于回环只读请求；令牌只在内存中使用，不另行保存。`~/.gemini/antigravity/conversations/` 只列出 `.db` 文件名并读取 `.db` 与 `.db-wal` 的文件身份、大小和修改时间，用来判断会话是否有新内容，不打开会话库。App 返回的模型目录（模型 ID、内部名称、显示名和读取时间）保存在现有用量数据库的 metadata 中，已下架的条目保留，供历史会话解析模型名。App 返回的会话标题与内部会话摘要保存在私有同步游标中，关闭 App 后仍可显示原名；标题变化只更新元数据，不重建历史记录。

Antigravity CLI（`agy`）的会话用量只读导入，与 App 同记在客户端 Antigravity 下。读取两类文件：`~/.gemini/antigravity-cli/brain/<会话 ID>/.system_generated/logs/transcript_full.jsonl`（会话记录）和 `~/.gemini/antigravity-cli/conversations/<会话 ID>.db`（会话库）。会话记录逐行读取，只取模型步骤的 Token 数、模型名、步骤序号、时间、状态与错误码，消息正文只在内存中用于查找“Model Selection”设置变更和归类失败步骤的错误；会话库只查询 `steps` 与 `gen_metadata` 两张表里对应步骤的元数据，取思考 Token、缓存写入、响应标识和模型标识。保存到用量数据库的只有 Token 数、模型名与显示名、思考强度、时间、错误码，以及会话 ID 与响应标识的 SHA-256 摘要；消息正文、提示词、工具参数和文件路径都不保存。与 App 目录不同，CLI 的会话库会被打开，但只读且不跟随符号链接：`-wal` 与 `-shm` 没有同时存在时按不可变文件打开，只读库文件本身，不产生任何附属文件；两者都在时经日志读取，日志的共享索引同样只读打开，不写入、不新建也不整理库、日志和索引。`~/.gemini` 解析后的目录以下，凡要经过符号链接才能到达的会话目录、会话记录或会话库一律不读。单行超过 32 MiB 的会话记录报告为未同步，超过 32 MiB 的库字段不读取。读取位置（文件身份、偏移、末段摘要、修改时间、最近选择的模型显示名、步骤序号倒退的次数与各步骤首次执行所在的轮次、等待下一行的末尾步骤位置，以及会话库与其日志的文件身份、大小和修改时间）保存在现有用量数据库的同步游标中，不新增状态文件或后台任务，也不新增 SQL 列，来源由记录已有的传输字段区分（`cli_file`）。agy 与 App 共用同一份登录，记录按请求时间归属到账号库激活时间记录中当时的当前账号，只保存账号 ID。经 Vela 网关的 agy 请求与对应的会话记录按响应标识摘要合并（读不到标识时沿用现有的唯一指纹规则），只计一次。

Antigravity CLI 的 `settings.json` 保存前，上一版内容私有备份到 `~/.vela/previous-antigravity-cli-settings.json`，供配置页“恢复上次配置”使用。

Antigravity 网关的供应商库与模型列表保存在 `~/.vela/antigravity/`；网关运行期间该目录另有 `agy.env`（0600，本地地址与本地令牌），停用或退出时删除。shell 启动文件中 `# >>> vela agy >>>` 与 `# <<< vela agy <<<` 之间的函数块由 Vela 写入，手动停用网关时移除，其余内容不改动。

旧版本以 `agy` 为客户端保存的历史日志与用量记录仍可读，用量页同样显示为 Antigravity，但不并入 Antigravity 的筛选、独立页和账单。

Antigravity OAuth 账号实际观测的 5h／7d 周期边界与显式额度刷新时间保存在现有用量数据库的 metadata 中（会话同步仅在周期变化时写入，显式额度刷新同步更新刷新时间）；不新增状态文件或后台轮询。账号信息与凭据只在 Rust 读取，前端周期结果只包含账号名称、ID、边界与汇总。macOS 上 App 的 OAuth 登录只读取登录钥匙串中的 Antigravity 项目，通过系统 `/usr/bin/security` 访问（写回经 `security -i` 标准输入传入，命令上限 4096 字节），并按 `~/Library/Keychains/login.keychain-db` 的 `(ino, len, modified_ns)` 指纹缓存成功读取结果，未变化时不重复启动 `security` 子进程或解析账号库；写回或删除前后立即失效缓存。不再读取、同步或删除旧 OAuth 令牌文件。账号归属使用现有激活时间记录，同账号令牌刷新不重置周期起点。Windows 上先读“凭据管理器”中的 Antigravity 登录（目标名 `gemini:antigravity`），没有时读令牌文件；写回同一位置，超过 2560 字节时改写令牌文件。
