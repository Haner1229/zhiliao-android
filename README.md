# 知了（Android）

面向零基础成人、以日常生活与社交为目标的英语学习应用，**离线优先**——
2968 条词表、41552 道客观题、真人发音与本地内容库全部内置，
不联网、不配置 AI 也能完整学习、训练、复习、阅读与输出。
**最低支持 Android 8.0（API 26）。**

## 开发背景

本项目由一位**编程小白**从零完成：从 macOS 版移植到 Android、UI 调整、
代码编写、真机调试、构建与签名，全程通过 **WorkBuddy** 协作开发，
使用 **Hy4 flash 模型**。项目坚持本地优先、隐私优先，不内置任何 API Key。

## 核心机制

- **隐形分级**：A1→A2→B1→B2 后台递进，前台只显示「阶段 X/4」，达到 80% 解锁下一阶段
- **FSRS 间隔复习**：内联 FSRS-4.5 推理公式，在遗忘临界点安排复习，无外部 crate 依赖
- **二元输入、系统评级**：用户只做「认识 / 陌生」判断，四档评级由系统依据行为判定，不可手动选择
- **误点纠错**：提交前保存整行快照，「← 上一个」精确回滚证据分、稳定性与复习日期
- **语块优先**：单词与词组 / 搭配 / 习语同等地位（词表 2968 条：单词 1457、语块 1511）
- **AI 可选**：未配置服务商或断网时核心功能照常可用；配置后解锁定制短文与三维评分

## 主要功能

- **学习**：词块 → 发音 → 例句（先猜）→ 中文 → 二元判断；2968 条预生成真人发音可离线播放
- **训练**：挖空选词 / 例句选词 / 释义选词三题型，取自 41552 道预置客观题，答案唯一
- **阅读**：本地词库按掌握度组织短文（新词 ≤3），点高亮词查释义；AI 生成失败自动降级本地
- **输出**：4 个生活情境 + 文本输入，本地词块评分或 AI 三维评分；语音输入使用手机输入法
- **设置**：每日新词上限、词族调度、发音语速、内容模式、外观三态、数据备份导入 / 导出
- **AI 服务库**：8 种预设（DeepSeek / 通义 / Kimi / GLM / 豆包 / OpenAI / Ollama / 自定义）+ 新增 / 编辑 / 测试连接 / 设为当前 / 删除；密钥存本机私有文件（权限 600、不随备份导出）

## 技术与适配

- Tauri 2 Android + React 18 + TypeScript + Rust（rusqlite bundled、reqwest rustls）
- 最低 Android 8.0（API 26），targetSdk 36；包名 `com.zhiliao.android`
- 单 APK 约 116 MB，含 arm64 / armv7 / x86 / x86_64 四种架构
- 发音走 Rust 读取音频字节转 data URL，前端 `<audio>` 播放，失败回退系统 TTS
- 数据全部存本机 SQLite；备份 JSON 剥离密钥；应用不内置任何 API Key

## 从源码构建

需要 Node.js 20+、Rust 1.77+、Python 3、JDK 17、Android SDK（NDK 27.2）。

```bash
npm install

# 生成只读本地内容库（约 40MB，核心功能依赖；无需网络与 AI）
python3 scripts/gen_content_pack.py

# 生成真人级发音（约 40MB，需要网络下载 Edge TTS；不做则发音不可用）
python3 -m pip install edge-tts && python3 scripts/gen_audio.py

export JAVA_HOME=/path/to/jdk-17
export ANDROID_HOME=/path/to/Android/sdk

# 构建 universal release（输出 APK 与 AAB）
npm run tauri android build
```

产物在 `src-tauri/gen/android/app/build/outputs/apk/universal/release/`。
内容包、音频、签名密钥均为本地生成物，不入库。

构建本次版本时，Gradle 9.9.2 从腾讯云镜像下载后放入 wrapper 缓存；若首次构建卡在 Gradle 下载，可自行配置镜像或代理。

## 签名

仓库不含签名密钥。首次发布需自行生成 keystore：

```bash
keytool -genkeypair -v -keystore signing/zhiliao.jks -alias zhiliao \
  -keyalg RSA -keysize 2048 -validity 10000
```

构建后对齐并签名：

```bash
BT=$ANDROID_HOME/build-tools/36.0.0
cp src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release-unsigned.apk signing/app-unsigned.apk
$BT/zipalign -f 4 signing/app-unsigned.apk signing/app-aligned.apk
$BT/apksigner sign --ks signing/zhiliao.jks --ks-key-alias zhiliao \
  --out signing/zhiliao-v0.3.6.apk signing/app-aligned.apk
$BT/apksigner verify signing/zhiliao-v0.3.6.apk
```

`signing/` 已在 `.gitignore` 中，不会被提交。

## 隐私

- 学习记录、句子银行、错误日志全部保存在本机 SQLite，默认不上传
- 应用不内置任何 AI API Key；密钥由用户自行录入并保存在本机私有文件（权限 600，不随备份导出）
- 备份导出剥离密钥；应用不使用麦克风与语音识别权限

## 验证状态

- 已在小米 2211133C（Android 16 / API 36，arm64-v8a）真机安装验证
- 首启导入 2968 条词条；设置页显示语境题 41552、搭配 15110
- 三栏导航、分段控件、今日 / 卡片 / 训练 / 阅读 / 输出 / 设置各页均真机截图确认
- 发音经真机点击确认可播放（data URL 通道 + TTS 兜底）
- Rust 单元测试 47 项 + 集成测试 5 项通过；前端 TypeScript 构建通过

## 已知限制（MVP）

- 英文释义质量分级：约 42% 来自 WordNet，2% 来自词典 API，其余约 52% 为结构模板兜底，只描述用法类别
- 配图覆盖 A/B 级 395 词，Abstract 词（C 级）不配图
- 本地阅读短文由例句拼接，连贯性有限；AI 模式生成自然短文但需联网与 Key
- 本地评分只评词块使用，不判断语义与语法正确性，AI 评分才覆盖三维

## 许可证

MIT
