import { translations1 } from "./i18n/translations1.js";
import { translations2 } from "./i18n/translations2.js";
import { translations3 } from "./i18n/translations3.js";
export const ZH_TO_EN = [...translations1, ...translations2, ...translations3];

export const EN_TO_ZH = new Map([
  ["Signing in may select a different account library. Your current library stays on this device. Review the selected library before linking sync.", "登录可能切换到其他账户的记忆库。当前记忆库仍保留在此设备上。关联同步前，请核对所选记忆库。"],
  ["MCP & LAN Access", "MCP 与局域网接入"],
  ["Allow LAN devices & Agents", "允许局域网设备与 Agent 接入"],
  ["Localhost connects without a token; when enabled, other LAN machines or Agents can connect using an access token.", "本机回环免密连接；开启后，局域网其他设备或 Agent 可使用访问令牌接入。"],
  ["LAN listener", "局域网监听"],
  ["Access token", "访问令牌"],
  ["Update Client2, Runtime and CLI together on the selected channel.", "按所选频道统一更新 Client2、Runtime 和 CLI。"],
  ["Update Channel", "更新频道"],
  ["Choose Release for stable builds or Dev for preview builds.", "选择 Release 获取正式版，或选择 Dev 获取测试预览版。"],
  ["Release", "Release"],
  ["Dev", "Dev"],
  ["MCP Server", "MCP 服务"],
  ["Local MCP (No Auth)", "本机 MCP（免密直连）"],
  ["LAN MCP (Bearer Auth)", "局域网 MCP（令牌授权）"],
  ["Local 127.0.0.1 connects without a token; LAN clients require a Bearer token.", "本机 127.0.0.1 免密直连；局域网客户端需携带 Bearer 令牌访问。"],
  ["Copy Local MCP Config", "复制本机 MCP 配置"],
  ["Copy LAN MCP Config", "复制局域网 MCP 配置"],
  ["MCP configuration copied.", "已复制本机 MCP 配置。"],
  ["LAN MCP configuration copied.", "已复制局域网 MCP 配置。"],
  ["Save", "保存"],
  ["Sync now", "立即同步"],
  ["Link library to sync", "关联记忆库并同步"],
  ["Pull cloud changes first, then upload eligible local memories to this account?", "先拉取云端更改，再将符合条件的本机记忆上传到此账户？"],
  ["Sync target changed. Review the account and library again.", "同步目标已更改，请重新核对账户和记忆库。"],
  ["Remove account", "移除账户"],
  ["Remove this saved account and its local library? Export memories first.", "移除此账户及其本机记忆库？请先导出记忆。"],
  ["Account & Sync","账户与同步"],
  ["Password login","密码登录"],
  ["Register account","注册账户"],
  ["Session saved", "已保存会话"],
  ["Sync ready", "同步已就绪"],
  ["Sync locked", "同步已锁定"],
  ["Sync not linked", "未关联同步账户"],
  ["Sync unavailable", "同步不可用"],
  ["Sync status unknown", "同步状态未知"],
  ["Local memories", "本机记忆"],
  ["Pending changes", "待同步更改"],
  ["Sign out of sync", "退出同步账户"],
  ["Signing out keeps this library and pending changes on this device. Removing a local library is a separate action.", "退出后，本机仍保留记忆库和待同步更改。如需删除本机记忆库，请单独操作。"],
  ["Auto sync","自动同步"],
  ["Export Memories","导出记忆"],
  ["Import Memories","导入记忆"],
  ["Advanced","高级"],
  ["Custom Server URL","自定义服务器地址"],
  ["Change Master Password","更换主密码"],
  ["View sync conflicts","查看同步冲突"],
  ["Forget Local Identity","忘记本机身份"],
  ["Local paths","本机路径"],
  ["Export plaintext JSON from the active account and space. Switch account or space, then import to transfer memories. Diary source files are not included. Keep this file private.","导出当前账户与空间的明文 JSON。切换账户或空间后导入，即可迁移记忆。不包含日记源文件。请妥善保管此文件。"],
  ["Copy Install Prompt", "复制安装提示词"],
  ["Copy Generic MCP Prompt", "复制通用 MCP 提示词"],
  ["Installed", "已安装"],
  ["Install prompt copied.", "已复制安装提示词。"],
  ["Copy a prompt into your Agent to install Respire. Local detection refreshes when this window regains focus.", "将提示词复制到 Agent 中以安装 Respire。窗口重新获得焦点时会刷新本机检测结果。"],
  ["Auto-Update", "自动更新"],
  ["Update Client2, Runtime and CLI together on the stable channel.", "通过稳定通道统一更新 Client2、Runtime 和 CLI。"],
  ["Current Version", "当前版本"],
  ["Latest Version", "最新版本"],
  ["Runtime Data Directory", "Runtime 数据目录"],
  ["Open Folder", "打开文件夹"],
  ["Check for updates", "检查更新"],
  ["Update", "更新"],
  ["Restart & apply", "重启并应用"],
  ["Saved", "已保存"],
  ["Open Respire", "打开 Respire"],
  ["Local Memories", "本地记忆"],
  ["Cloud Memories", "云端记忆"],
  ["Pending Sync", "待同步"],
  ["Index Status", "索引状态"],
  ["Last Inference Time", "上次推理时间"],
  ["Last Sync Time", "上次同步时间"],
  ["Never", "从未"],
  ["Enabled", "已启用"],
  ["Yes", "是"],
  ["No", "否"],
  ["Telemetry preview unavailable", "无法获取遥测预览"],
  ["Usage Telemetry","使用遥测"],
  ["Share anonymous usage data","分享匿名使用数据"],
  ["Help improve Respire by sharing feature usage and time spent in views. Enabled by default.","分享功能使用情况和页面停留时长，帮助改进 Respire。默认启用。"],
  ["Preview telemetry","预览遥测数据"],
  ["Telemetry preview","遥测数据预览"],
  ["Endpoint","接收地址"],
  ["Skip to content", "跳到内容"],
  ["Workspace", "工作区"],
  ["Engine & Connections", "引擎与连接"],
  ["View Full Stats Table", "查看完整统计表"],
  ["Full Recall Statistics", "完整召回统计表"],
  ["Configure Agent", "配置 Agent"],
  ["Close Respire", "关闭 Respire"],
  ["Choose whether to exit the application or keep it running in the system tray.", "选择直接退出进程，或最小化到系统托盘继续在后台运行。"],
  ["Remember my choice (changeable in Settings)", "记住我的选择（可随时在设置中修改）"],
  ["Minimize to tray", "最小化到托盘"],
  ["Exit process", "直接退出"],
  ["When closing window", "关闭主窗口时"],
  ["Choose what happens when you click the window close button.", "点击窗口右上角关闭按钮时的默认行为。"],
  ["Ask every time", "每次询问"],
  ["Cancel", "取消"],
  ["Close", "关闭"],
  ["Main navigation", "主导航"],
  ["Management", "管理"],
  ["Sidebar layout", "侧栏布局"],
  ["Software UI language; you can also switch it from the top-right corner.", "软件界面语言；右上角也可以快速切换。"],
  ["Overview", "概览"],
  ["Memories", "记忆"],
  ["Diary", "日记"],
  ["Models & Index", "模型与索引"],
  ["Accounts & Spaces", "账户与空间"],
  ["Install", "安装"],
  ["Settings", "设置"],
  ["Updates", "更新"],
  ["Operations", "操作记录"],
  ["Diagnostics", "诊断"],
  ["Local workspace", "本机工作区"],
  ["Language", "语言"],
  ["English", "English"],
  ["Chinese", "中文"],
  ["Refresh", "刷新"],
  ["Theme", "界面主题"],
  ["System", "跟随系统"],
  ["Light", "亮色"],
  ["Dark", "暗色"],
  ["Compact layout", "紧凑布局"],
  ["Connecting to Runtime", "正在连接 Runtime"],
  ["Reading local status", "正在读取本机状态"],
  ["Sync status pending", "同步状态待确认"],
  ["Cause", "前因"],
  ["Action", "行为"],
  ["Result", "后果"],
  ["Trigger", "触发"],
  ["LAN Sharing", "局域网共享"],
  ["Allow LAN access (0.0.0.0)", "允许局域网访问 (0.0.0.0)"],
  ["Listen on all network interfaces for LAN clients. Disabled by default (loopback only).", "在所有网络接口上监听局域网客户端连接。默认关闭（仅限本机回环）。"],
  ["LAN status", "局域网状态"],
  ["Enabled (0.0.0.0)", "已启用 (0.0.0.0)"],
  ["Disabled (127.0.0.1 only)", "已关闭（仅 127.0.0.1）"],
  ["Configured (pending restart)", "已启用（等待重启生效）"],
  ["Disabled (pending restart)", "已关闭（等待重启生效）"],
  ["LAN token", "局域网令牌"],
  ["Configured (stored hash)", "已配置（已保存哈希）"],
  ["Configured (environment variable)", "已配置（环境变量）"],
  ["Invalid configuration", "配置无效"],
  ["Not configured", "未配置"],
  ["Generate / Reset LAN Token", "生成 / 重置局域网令牌"],
  ["Revoke LAN Token", "吊销局域网令牌"],
  ["Shown once only. Copy now and store securely.", "仅显示一次。请立即复制并妥善保存。"],
  ["Copy token", "复制令牌"],
  ["Dismiss", "关闭"],
  ["LAN token copied.", "已复制局域网令牌。"],
  ["Clipboard unavailable. Copy the token manually before dismissing.", "剪贴板不可用。请在关闭前手动复制令牌。"],
  ["Generating a new LAN token replaces any previously stored token and immediately invalidates older tokens.", "生成新局域网令牌将替换先前保存的令牌，并立即使旧令牌失效。"],
  ["Generate", "生成"],
  ["Revoking removes the stored LAN token hash and immediately blocks LAN clients using it.", "吊销将删除已保存的局域网令牌哈希，并立即拦截使用该令牌的局域网客户端。"],
  ["Revoke", "吊销"],
  ["LAN token revoked.", "已吊销局域网令牌。"],
  ["LAN sharing enabled.", "已启用局域网共享。"],
  ["LAN sharing disabled.", "已关闭局域网共享。"],
  ["LAN setting saved; restart local runtime to apply.", "局域网设置已保存；请重启本地 Runtime 使更改生效。"],
  ["Managed by environment variable; cannot revoke from settings.", "由环境变量管理；无法在设置中吊销。"],
  ["Report Issue", "反馈"],
  ["Report Issue / Feedback", "快速反馈"],
  ["Bug report", "Bug"],
  ["Feature request", "建议"],
  ["Checking...", "检测中"],
  ["GitHub CLI (gh) not found", "未找到 gh"],
  ["Description", "描述"],
  ["Include diagnostics", "附带诊断"],
  ["Star risense-ai/respire", "给项目点 Star"],
  ["Preview diagnostics", "预览诊断"],
  ["Local AI CLI", "AI CLI"],
  ["No local AI CLI", "无 AI CLI"],
  ["Open on GitHub", "打开 GitHub"],
  ["Copy Prompt", "复制提示词"],
  ["Launch AI Assistant", "启动 AI 诊断并提 Issue"],
  ["Prompt copied.", "已复制"],
  ["Opened GitHub issue page.", "已打开 GitHub"],
  ["Enter a description first.", "请输入描述"],
  ["Launched:", "已启动："],
  ["Action failed.", "失败"],
  ["Agent Integrations", "开发者与 Agent"],
  ["Developer & Agent Integrations", "开发者与 Agent 集成"],
  ["Connect Respire CLI, local MCP clients, and native Agent plugins without modifying your prompt files.", "通过 CLI、本地 MCP 与原生插件连接各类 Agent，不再向提示词文件注入内容。"],
  ["Developer Integrations", "开发者集成"],
  ["Agent Plugins & MCP", "Agent 插件与 MCP"],
  ["Detected tools are shown first. Toggles apply asynchronously in the background.", "已检测到的工具优先显示；开关立即返回并在后台异步配置。"],
  ["Detected legacy prompt blocks:", "检测到旧版提示词注入残留："],
  ["Clean up legacy prompt blocks", "一键清理旧残留"],
  ["Configuring in background...", "正在后台配置..."],
  ["Ready", "已就绪"],
  ["Not installed", "未安装"],
  ["Disabled", "已关闭"],
  ["Integrate with Respire CLI (rsrs)", "与 Respire CLI (rsrs) 集成"],
  ["Integrate with MCP clients", "与 MCP 客户端集成"],
  ["Copy MCP Config", "复制 MCP 配置"],
  ["Clear MCP Grants", "清除 MCP 授权"],
  ["Record and display Agent activity", "记录并显示 Agent 活动"],
  ["Log recall and write calls from CLI, MCP, and plugins.", "记录来自 CLI、MCP 与插件的召回和写入流水。"],
  ["View Activity", "查看活动"],
  ["Plugin", "插件"],
  ["Connected", "已连接"],
  ["Detected", "已检测到"],
  ["Not detected", "未检测到"],
  ["No Agent targets available.", "暂无可用的 Agent 目标。"],
  ["No detected Agents yet.", "暂未检测到本机 Agent。"],
  ["Hide undetected tools", "收起未检测到的工具"],
  ["Show undetected tools", "展开未检测到的工具"],
  ["Applying in background...", "已在后台开始配置..."],
  ["Cleared MCP configurations:", "已清除 MCP 配置："],
  ["Cleaned legacy prompt blocks:", "已清理旧版提示词块："],
  ["Continue", "继续"],
  ["Apply in background & continue", "后台配置并继续"],
  ["Bundled baseline", "客户端内置基准"],
  ["Checking embedded CLI...", "正在检查内置 CLI..."],
  ["Installing rsrs CLI...", "正在安装 rsrs CLI..."],
  ["Configuring user PATH...", "正在配置用户环境变量 PATH..."],
  ["CLI ready", "CLI 已就绪"],
  ["Checking configuration file...", "正在检查配置文件..."],
  ["Writing MCP server entry...", "正在写入 MCP 服务配置..."],
  ["Verifying MCP configuration...", "正在校验 MCP 配置..."],
  ["MCP connected", "MCP 已连接"],
  ["MCP disconnected", "MCP 已断开"],
  ["Syncing plugin package...", "正在同步插件包..."],
  ["Downloading plugin package...", "正在下载插件包..."],
  ["Verifying plugin package...", "正在校验插件包..."],
  ["Installing plugin via Agent CLI...", "正在通过 Agent CLI 安装插件..."],
  ["Writing MCP configuration...", "正在写入 MCP 配置..."],
  ["Verifying installation...", "正在校验安装结果..."],
  ["Plugin connected", "插件已连接"],
  ["Removing Agent integration...", "正在移除 Agent 集成..."],
  ["Removing MCP configuration...", "正在移除 MCP 配置..."],
  ["Disconnected", "已断开"],
  ["Package ready — load folder in host", "插件包已就绪，请在宿主界面加载目录"],
  ["Package ready · Load folder in host", "插件包已就绪 · 请在宿主界面加载目录"],
  ["Copy Path", "复制路径"],
  ["Plugin folder path copied.", "已复制插件目录路径。"],
  ["Enabling local MCP endpoint...", "正在启用本机 MCP 端点..."],
  ["Removing local MCP entries...", "正在移除本机 MCP 配置..."],
  ["Local MCP enabled", "本机 MCP 已启用"],
  ["Local MCP disconnected", "本机 MCP 已断开"],
  ["CLI ready (manual PATH setup needed)", "CLI 已就绪（需手动配置 PATH）"],
  ["Removing shell PATH entry...", "正在移除 PATH 配置..."],
  ["Saving CLI preference...", "正在保存 CLI 偏好..."],
  ["CLI disconnected", "CLI 已断开"],
]);

const PHRASES = [
  [/显示其余 (\d+) 个/g, "Show $1 more", "显示其余 $1 个"],
  [/收起 (\d+) 个/g, "Fold $1", "收起 $1 个"],
  [/(\d[\d,]*) 条记忆/g, "$1 memories", "$1 条记忆"],
  [/总(计)? (\d[\d,]*) 条，包含已删除记录/g, "Total $2 records, including deleted records", "总$1 $2 条，包含已删除记录"],
  [/(\d[\d,]*) 项冲突/g, "$1 conflicts", "$1 项冲突"],
  [/已载入 (.+?) \/ (.+?) 条 · 已选 (.+?) 条/g, "Loaded $1 / $2 · selected $3", "已载入 $1 / $2 条 · 已选 $3 条"],
  [/检索返回 (.+?) 条；搜索覆盖整库/g, "Retrieved $1; search covers all memories", "检索返回 $1 条；搜索覆盖整库"],
  [/图谱显示 (\d[\d,]*) 个已载入节点/g, "Graph shows $1 loaded nodes", "图谱显示 $1 个已载入节点"],
  [/显示第 (\d+)–(\d+) 条，共 ([\d,]+) 条记忆/g, "Showing $1–$2 of $3 memories", "显示第 $1–$2 条，共 $3 条记忆"],
  [/第 (\d+) \/ (\d+) 页 · 共 ([\d,]+) 条/g, "Page $1 / $2 · $3 total", "第 $1 / $2 页 · 共 $3 条"],
  [/本页之外 (\d+) 条关系：(.+)/g, "$2 · $1 relations outside this page", "本页之外 $1 条关系：$2"],
  [/再显示 (.+?) 条/g, "Show $1 more", "再显示 $1 条"],
  [/耗时 (.+?) ms · 返回 (.+?) 条/g, "Elapsed $1 ms · returned $2", "耗时 $1 ms · 返回 $2 条"],
  [/正在验证第 (.+?) \/ 9 轮，完成 (.+?) 轮。/g, "Verifying round $1 / 9; completed $2 rounds.", "正在验证第 $1 / 9 轮，完成 $2 轮。"],
  [/请求失败 \((\d+)\)/g, "Request failed ($1)", "请求失败 ($1)"],
  [/请求 (.+?) 的结果未确认。请保留请求编号并查看诊断信息，不要重复提交。/g, "The result for request $1 is unconfirmed. Keep the request ID and check Diagnostics; do not submit it again.", "请求 $1 的结果未确认。请保留请求编号并查看诊断信息，不要重复提交。"],
  [/请求 (.+?) 的回执读取失败，结果尚未确认。请保留请求编号并查看诊断信息，不要重复提交。/g, "Reading the receipt for request $1 failed; the result is unconfirmed. Keep the request ID and check Diagnostics; do not submit it again.", "请求 $1 的回执读取失败，结果尚未确认。请保留请求编号并查看诊断信息，不要重复提交。"],
  [/^已选 (\d+) \/ (\d+) 个$/g, "$1 of $2 selected", "已选 $1 / $2 个"],
  [/已启用 (.+?) 模式/g, "Enabled $1 mode", "已启用 $1 模式"],
  [/上次验证 (.+)/g, "Last verified $1", "上次验证 $1"],
  [/已切换使用 (.+?) · (.+?)，真实推理验证通过。/g, "Switched to $1 · $2; the real inference check passed.", "已切换使用 $1 · $2，真实推理验证通过。"],
  [/^已注入且最新/g, "Injected and current", "已注入且最新"],
  [/^已注入但过期/g, "Injected but outdated", "已注入但过期"],
  [/^未注入/g, "Not injected", "未注入"],
  [/^应用未检测到/g, "App not detected", "应用未检测到"],
  [/^插件源目录已就绪/g, "Plugin source directory ready", "插件源目录已就绪"],
  [/^插件未安装/g, "Plugin not installed", "插件未安装"],
  [/^注入 (.+) 提示词$/g, "Inject $1 prompt", "注入 $1 提示词"],
  [/^安装 (.+) 插件$/g, "Install $1 plugin", "安装 $1 插件"],
  [/^将写入 (.+?) 的提示词。$/g, "The prompt will be written to $1.", "将写入 $1 的提示词。"],
  [/^将按当前模式更新 (.+?) 的提示词。$/g, "The prompt for $1 will be updated in the current mode.", "将按当前模式更新 $1 的提示词。"],
  [/^将移除 (.+?) 中的注入内容。$/g, "The injected content in $1 will be removed.", "将移除 $1 中的注入内容。"],
  [/^启用 (.+)$/g, "Enable $1", "启用 $1"],
];

let language = "en";

const lookup = () => (language === "zh" ? new Map(EN_TO_ZH) : new Map(ZH_TO_EN));

function replacePhrases(text) {
  let result = text;
  for (const [pattern, en, zh] of PHRASES) result = result.replace(pattern, language === "zh" ? zh : en);
  return result;
}

function translateText(node, dictionary) {
  if (node.closest?.("pre,textarea,.reading-content,.memory-title")) return;
  const original = node.nodeValue;
  if (!original.trim()) return;
  const trimmed = original.trim();
  const translated = dictionary.get(trimmed);
  if (translated && translated !== trimmed) {
    node.nodeValue = original.replace(trimmed, translated);
    return;
  }
  const replaced = replacePhrases(original);
  if (replaced !== original) node.nodeValue = replaced;
}

function translateAttributes(root, dictionary) {
  for (const element of root.querySelectorAll("[title],[placeholder],[aria-label]")) {
    if (element.matches?.(".memory-title")) continue;
    for (const name of ["title", "placeholder", "aria-label"]) {
      const value = element.getAttribute(name);
      if (!value) continue;
      const translated = dictionary.get(value.trim()) || replacePhrases(value);
      if (translated !== value) element.setAttribute(name, translated);
    }
  }
}

function walkText(root, callback) {
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) callback(walker.currentNode);
}

export function applyTranslations(root = document) {
  if (root === document) document.documentElement.lang = language === "zh" ? "zh-CN" : "en";
  const dictionary = lookup();
  walkText(root, (node) => translateText(node, dictionary));
  if (root !== document && root.nodeType === Node.ELEMENT_NODE) translateAttributes(root, dictionary);
  else translateAttributes(document.body, dictionary);
}

export function setLanguage(value) {
  language = value === "zh" ? "zh" : "en";
  localStorage.setItem("respire-language", language);
  applyTranslations();
}

export const currentLanguage = () => language;
export const t = (text) => language === "zh" ? (EN_TO_ZH.get(text) || text) : (new Map(ZH_TO_EN).get(text) || text);
