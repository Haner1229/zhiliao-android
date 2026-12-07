# 知了

面向零基础成人、以日常生活与社交为目标的英语学习桌面应用。macOS + Tauri 2。

## 核心机制

- **隐形分级**：A1→A2→B1→B2 后台递进，前台只显示"阶段 X/4"，达到 80% 解锁下一阶段
- **FSRS 精确复习**：官方 `fsrs` crate，在遗忘临界点安排出现
- **系统评级**：用户只做"认识/陌生"二元输入；陌生/认识/理解/熟练四档由系统依据行为判定，不可手动选择
- **误点纠错**：提交前保存整行快照，「← 上一个」精确回滚证据分、稳定性、FSRS 日期与评级后退回上一词，不留污染记录
- **语块优先**：单词与词组/搭配/习语同等地位（词表 2968 条，单词 1457、语块 1511）
- **AI 可选**：AI 属于服务层，未配置服务商或断网时，学习/训练/复习完整可用

## 当前功能（v0.3.6）

- 2968 条词表内置，首次启动自动导入本地 SQLite
- 2968 条例句与中文翻译已预生成（`scripts/gen_examples_ai.py` 用 AI 按真实使用场景生成，`examples_ai.jsonl` 为权威数据源并固化进词库种子；`gen_examples.py` 负责回填，无模板兜底（缺例句会明确报错））
- 2968 条英文释义已预生成（`scripts/gen_definitions.py`，WordNet + 词典 API + 结构模板三级来源）
- 2968 条真人级发音已预生成（`scripts/gen_audio.py`，Edge TTS en-US-JennyNeural，约 40 MB 本地缓存，可离线播放）；学习页词条下有「听发音」按钮
- 今天概览：阶段进度、待复习、新词配额
- 学习模式：词块 → 发音 → 例句（先猜）→ 点开中文 → 二元判断；误点可用「← 上一个」撤销并退回重选
- 训练模式三题型：例句挖空选词、例句选词、释义选词，全部取自 41552 道预置客观题（覆盖全部 2968 词，答案唯一）；答错自动记入错误日志
- 本地内容库默认：只读 `content_pack.db`（短文、语境题、搭配、译文）随构建由 `scripts/gen_content_pack.py` 复现；AI 为可选增强，断网或未配 Key 时核心功能完整可用
- 系统评级只读展示（含判定依据、出现节奏）
- AI 服务库：8 种预设（DeepSeek/通义/Kimi/GLM/豆包/OpenAI/Ollama/自定义）+ 新增/编辑/测试连接/设为当前/删除；密钥存本机私有文件（权限 600、不随备份导出）、界面只显掩码；删除当前调用方自动回退；无服务商时核心功能照常可用
- 阅读模式：本地词库按评级组织短文（优先已掌握词，新词≤3），点高亮词查释义；配置 AI 后可生成定制短文，失败自动降级本地
- 输出模式：4 个生活情境 + 文本输入；**语音输入**（macOS 原生 Speech Framework，按「语音输入」说话后点「停止」，转写填入输入框，首次需授权麦克风与语音识别）；本地词块评分或 AI 三维评分；正确输出自动入句子银行并按间隔复习
- 训练答错自动记入错误日志，供难点模式优先取用
- 难度自适应：按当前阶段调整阅读新词配额（A1=1→B2=4）；发音语速可在设置页选择自动 / 0.75x / 1x / 1.25x；所有词默认独立入队学习，词族卡仅作展示，勾选「按族合并」才按族去重调度
- 今日页统计：已学条目、评级分布、顽固词块 Top 3（按词族口径）
- 设置页数据备份：导出 JSON（剥离所有 AI 密钥）；导入备份按同 ID 覆盖合并，自动跳过词库中不存在的记录
- 外观三态切换：自动（跟随系统）/ 浅色 / 深色，选择持久化在本机；对比度按 WCAG AA 校验，评级色条带无障碍标签与形状区分
- AI 调用不阻塞界面：所有网络请求在线程池执行，数据库仅短时读写；失败原因在页面内显示并自动降级本地

## 从源码运行

```bash
npm install
# 生成只读本地内容库（约 40MB，核心功能依赖；无需网络与 AI）
python3 scripts/gen_content_pack.py
# 生成真人级发音（约 40MB，需要网络下载 Edge TTS；不做则发音不可用）
python3 -m pip install edge-tts && python3 scripts/gen_audio.py
# 编译语音输入助手（macOS，可选；不做则语音输入不可用，其余功能正常）
swiftc -O src-tauri/asr/zhiliao_asr.swift -o src-tauri/binaries/zhiliao_asr-aarch64-apple-darwin
npm run tauri dev
```

需要 Node.js 20+、Rust 1.77+、Python 3、macOS 11+（语音输入助手需 Xcode Command Line Tools 的 `swiftc`）。音频、内容包、语音助手均为生成物，不入库；CI 会用同一脚本复现。
Apple Silicon 后缀为 `aarch64-apple-darwin`；Intel Mac 改为 `x86_64-apple-darwin` 并同步修改 `src-tauri/src/asr.rs` 与 `tauri.conf.json` 的 `externalBin` 命名。

## 构建发布版

```bash
npm run tauri build
```

产物在 `src-tauri/target/release/bundle/`。

## 发布到 GitHub（开源分发，不走 App Store）

安装包不入库，统一走 GitHub Releases。首次发布需要你自己的 GitHub 账号（本项目不内置任何凭证）：

```bash
# 1. 在 GitHub 网页新建一个空仓库（例如 yourname/zhiliao），不要勾选 README/LICENSE
# 2. 添加远端并推送（HTTPS 方式的密码处填 Personal Access Token，不是账号密码）
git remote add origin https://github.com/<你的用户名>/zhiliao.git
git push -u origin main

# 3. 打 tag 触发 GitHub Actions 自动构建并上传 dmg
git tag v0.3.6
git push origin v0.3.6
```

HTTPS 推送需要在 GitHub → Settings → Developer settings → Personal access tokens → Tokens (classic) 勾选 `repo` 生成 token；也可改用 SSH 远端（`git@github.com:<用户>/zhiliao.git`，需先生成并添加 SSH key），或安装 `gh` 后执行 `gh auth login` 走浏览器授权。

`.github/workflows/release.yml` 会在 tag 推送后：编译语音助手（universal）、用脚本复现音频与内容包、构建 Tauri app、兜底打包 dmg、创建 GitHub Release。若 `github.com` 直连超时，请配置代理。

## 安装未签名版本

本项目开源分发，不做 Apple 签名或公证。首次打开：

1. 打开 `dmg`，把「知了」拖进「应用程序」
2. 首次启动时 macOS 会提示"无法打开，因为来自身份不明的开发者"
3. 在「应用程序」中**右键点击「知了」→ 打开**，在弹窗中再次点「打开」

若仍被拦截，可在终端执行：

```bash
xattr -cr /Applications/知了.app
```

## 隐私

- 学习记录、句子银行、错误日志全部保存在本机 SQLite，默认不上传
- 应用不内置任何 AI API Key；密钥由用户自行录入并保存在本机私有文件（权限 600，不随备份导出）
- 备份导出剥离密钥；崩溃报告不含配置或学习数据

## 已知限制（MVP）

- **英文释义质量分级**：约 42% 来自 WordNet（真实英英释义，质量好）、2% 来自词典 API、其余约 52% 为结构模板兜底（只描述用法类别，不保证精确词义）。AI 接入后可批量精修。
- **配图覆盖 A/B 级 395 词**：512×512 WebP，Abstract 词（C 级）不配图、用例句理解。
- **阅读短文是例句拼接**：本地模式把词库例句拼成段落，连贯性有限；AI 模式生成自然短文但需联网与 Key。
- **本地评分只评词块使用**：不判断语义与语法正确性，AI 评分才覆盖三维；未配置 AI 时不要把它当作语法反馈。
- **密钥存储说明**：macOS 上 keyring 3.x 写入的条目无法跨进程读回，已改为本机私有文件（权限 600，路径 `~/Library/Application Support/com.zhiliao.app/ai_keys.json`），不随备份导出。
- **未验证项**：菜单栏图标材质、大字号 200%、Reduce Motion 需在真机回归。

## 验证状态

- Rust 单元测试 47 项 + 集成测试 5 项全部通过（评级判定、遗忘降级、解锁阈值、误点纠错、AI 库增删激活、阅读生成、输出评分、句子银行、难度自适应、内容包取题）
- 前端 TypeScript 构建通过；v0.3.6 DMG 57MB 打包并挂载验证
- v0.3.6 修复：窗口变窄时按钮文字换行（统一 `white-space: nowrap` + 禁止 flex 压缩）
- 内容包 41552 道客观题覆盖全部 2968 词，空 `item_id` 为 0，短语挖空病句已修复
- macOS 真机确认：发音与语速、语音输入、深色模式、AI 短文/评分、派生词展示、三种题型展示均正常
- 数据校验：11 个字段零空值，10% 抽检例句含目标词 100%，2968 条发音文件全部生成

## 许可证

MIT
