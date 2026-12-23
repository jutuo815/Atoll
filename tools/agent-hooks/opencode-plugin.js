// Atoll Agent Hook · OpenCode 插件（只读 DB 探针，不依赖 OpenCode 的事件 API）
//
// 用法：复制到 %USERPROFILE%\.config\opencode\plugins\atoll-status.js 后重开 OpenCode
//   （或跑 tools\agent-hooks\install-opencode.ps1）。
//
// 为什么是 DB 探针：OpenCode 各版本的插件事件名不一致，接错一个就会把插件整个报错掉。
// OpenCode 自己把会话状态落在 SQLite（WAL）里，这里只读打开它，看「最新活跃会话」：
//   · 最新一条 session_message 是 assistant 且没有 completed → 还在跑
//       - 最新 tool part 是 error   → err
//       - 最新 tool part 是 running → run（环礁旋转，带工具名）
//       - 否则                      → thinking（新 user 消息进来时带前 60 字）
//   · 最新一条是 assistant 且 completed，或 idle，或 session time_idle >= time_busy → done + 用时
// 同一状态 15s 内不重发，状态一变立刻发。只 POST http://127.0.0.1:17850/signal（app=OpenCode）；
// Atoll 没开（连接被拒/不可达）就静默跳过；4xx/5xx 或其他失败打到插件日志，读不到库/表结构变了也不会影响 OpenCode。
//
// 注意：这是 ES module，允许顶层 await（OpenCode 插件本来就是 ESM），所以本文件没有 export default。
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

const APP = "OpenCode";

// 桥接凭据从 %APPDATA%\atoll\bridge.json 读取；环境变量 ATOLL_SIGNAL_PORT /
// ATOLL_SIGNAL_TOKEN 优先于文件记录值。
function readBridge() {
  let port = 17850;
  let token = "";
  const file = join(process.env.APPDATA || homedir(), "atoll", "bridge.json");
  try {
    const j = JSON.parse(readFileSync(file, "utf8"));
    if (j && typeof j === "object") {
      port = Number(j.port) || port;
      token = String(j.token || "");
    }
  } catch (_) {}
  if (process.env.ATOLL_SIGNAL_PORT) port = Number(process.env.ATOLL_SIGNAL_PORT) || port;
  if (process.env.ATOLL_SIGNAL_TOKEN) token = process.env.ATOLL_SIGNAL_TOKEN;
  return { port, token };
}

const BRIDGE = readBridge();
const SIGNAL = `http://127.0.0.1:${BRIDGE.port}/signal`;
const DB = join(homedir(), ".local", "share", "opencode", "opencode.db");
const STATE_DIR = join(homedir(), ".local", "share", "opencode", "atoll");
const STATE_FILE = join(STATE_DIR, "hook-state.json");
const INTERVAL_MS = 1200;
const RESEND_MS = 15000;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function loadState() {
  try {
    const j = JSON.parse(readFileSync(STATE_FILE, "utf8"));
    if (j && typeof j === "object") return j;
  } catch (_) {}
  return { lastUser: {} };
}

function saveState(s) {
  try {
    mkdirSync(STATE_DIR, { recursive: true });
    writeFileSync(STATE_FILE, JSON.stringify(s));
  } catch (_) {}
}

async function post(state, extra = {}) {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), 900);
  try {
    const headers = { "Content-Type": "application/json" };
    if (BRIDGE.token) headers["Authorization"] = `Bearer ${BRIDGE.token}`;
    const resp = await fetch(SIGNAL, {
      method: "POST",
      headers,
      body: JSON.stringify({ app: APP, state, ttl: 300, ...extra }),
      signal: ctrl.signal,
    });
    // 已连上但被拒（4xx/5xx）：打到插件日志，不静默吞掉
    if (!resp.ok) console.error(`[atoll] 信号被拒 HTTP ${resp.status}`);
  } catch (err) {
    // Atoll 没在跑（连接被拒/不可达）：静默跳过；其余失败打到插件日志
    const code = err?.cause?.errno || err?.cause?.code || "";
    const offline = ["ECONNREFUSED", "ENOTFOUND", "EHOSTUNREACH", "ECONNRESET"].includes(code);
    if (!offline) console.error(`[atoll] 信号上报失败：${err?.message || err}`);
  } finally {
    clearTimeout(timer);
  }
}

let db = null;
try {
  if (existsSync(DB)) {
    // Node 22+ / OpenCode 2.x：node:sqlite 是同步 API，最稳
    const mod = await import("node:sqlite");
    db = new mod.DatabaseSync(DB, { readOnly: true });
  }
} catch (_) {}

if (db) {
  const state = loadState();
  let lastSent = { key: "", at: 0 };

  const send = async (stateName, key, extra = {}) => {
    const now = Date.now();
    if (key === lastSent.key && now - lastSent.at < RESEND_MS) return;
    lastSent = { key, at: now };
    await post(stateName, extra);
  };

  const all = (sql, ...params) => {
    try {
      return db.prepare(sql).all(...params);
    } catch (_) {
      return [];
    }
  };

  const tick = async () => {
    const s = all(
      "SELECT id, directory, title, time_updated, time_busy, time_idle, idle_outcome FROM session_v2 ORDER BY time_updated DESC LIMIT 1"
    )[0];
    if (!s) return;
    const sid = s.id;
    const msgs = all(
      "SELECT type, data FROM session_message WHERE session_id = ? ORDER BY time_created DESC LIMIT 8",
      sid
    );
    const parts = all(
      "SELECT type, data FROM session_part WHERE session_id = ? ORDER BY time_updated DESC LIMIT 6",
      sid
    );
    const parse = (d) => {
      try {
        return JSON.parse(d || "{}");
      } catch (_) {
        return {};
      }
    };
    const top = msgs[0];
    const latestTool = parts.find((p) => p.type === "tool");
    const toolData = latestTool ? parse(latestTool.data) : {};
    const toolStatus = toolData?.state?.status || "";
    const toolName = toolData?.tool || toolData?.name || "";
    const userMsg = msgs.find((m) => m.type === "user");
    const userData = userMsg ? parse(userMsg.data) : {};
    const userAt = userData?.time?.created || 0;
    const topData = top ? parse(top.data) : {};
    const topTime = topData?.time || {};
    const idleNow = (s.time_idle || 0) >= (s.time_busy || 0);

    if (top && top.type === "assistant" && !topTime.completed) {
      if (toolStatus === "error") {
        await send("err", `err:${sid}:${topTime.created || 0}`, { text: `工具 ${toolName || "?"} 出错了` });
        return;
      }
      if (toolStatus === "running") {
        await send("run", `run:${sid}:${toolData.id || topTime.created || 0}`, {
          text: toolName ? `正在用 ${toolName}` : "正在执行工具",
        });
        return;
      }
      if (userAt && userAt > (state.lastUser[sid] || 0)) {
        state.lastUser[sid] = userAt;
        saveState(state);
        const prompt = String(userData?.text || userData?.content || "").slice(0, 60);
        await send("thinking", `user:${sid}:${userAt}`, { text: prompt || "思考中…", started_at: userAt });
        return;
      }
      await send("thinking", `think:${sid}:${topTime.created || 0}`, { text: "思考中…" });
      return;
    }

    if ((top && (top.type === "idle" || top.type === "assistant" && topTime.completed)) || idleNow) {
      let dur = 0;
      const busyAt = s.time_busy || topTime.created || 0;
      const idleAt = s.time_idle && s.time_idle >= busyAt ? s.time_idle : topTime.completed || 0;
      if (idleAt > (userAt || busyAt)) dur = idleAt - (userAt || busyAt);
      const failed = /error|fail|abort/i.test(String(s.idle_outcome || ""));
      await send(failed ? "err" : "done", `done:${sid}:${idleAt || s.time_updated}`, {
        text: failed ? "这轮出错了" : "这轮干完了",
        ...(dur > 0 ? { duration_ms: dur } : {}),
        ...(userAt ? { started_at: userAt } : {}),
      });
      return;
    }

    if (userAt && userAt > (state.lastUser[sid] || 0)) {
      state.lastUser[sid] = userAt;
      saveState(state);
      const prompt = String(userData?.text || userData?.content || "").slice(0, 60);
      await send("thinking", `user:${sid}:${userAt}`, { text: prompt || "思考中…", started_at: userAt });
    }
  };

  while (true) {
    try {
      await tick();
    } catch (_) {}
    await sleep(INTERVAL_MS);
  }
}
