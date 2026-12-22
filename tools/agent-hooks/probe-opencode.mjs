// Atoll OpenCode 状态探针（只读，给 install-opencode.ps1 -CheckOnly 与排错用）
// 输出一行 JSON：最新活跃会话 + 最新消息类型 + 最新工具状态
import { DatabaseSync } from "node:sqlite";
import { existsSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

const dbPath = join(homedir(), ".local", "share", "opencode", "opencode.db");
if (!existsSync(dbPath)) {
  console.log(JSON.stringify({ error: "no-opencode-db", dbPath }));
  process.exit(0);
}
try {
  const db = new DatabaseSync(dbPath, { readOnly: true });
  const sessions = db.prepare("SELECT id, directory, title, time_updated, time_busy, time_idle, idle_outcome FROM session_v2 ORDER BY time_updated DESC LIMIT 1").all();
  const s = sessions[0];
  if (!s) {
    console.log(JSON.stringify({ error: "no-session" }));
    process.exit(0);
  }
  const now = Date.now();
  const msgs = db.prepare("SELECT type, time_updated, data FROM session_message WHERE session_id = ? ORDER BY seq DESC LIMIT 3").all(s.id);
  const parts = db.prepare("SELECT type, time_updated, data FROM session_part WHERE session_id = ? ORDER BY time_updated DESC LIMIT 4").all(s.id);
  let topTool = "";
  for (const p of parts) {
    if (p.type !== "tool") continue;
    try {
      const j = JSON.parse(p.data || "{}");
      topTool = `${j.state?.status || "?"}:${j.tool || j.name || ""}`;
    } catch {}
    break;
  }
  console.log(
    JSON.stringify({
      session: s.id,
      dir: s.directory,
      updAgoS: Math.round((now - s.time_updated) / 1000),
      busyAgoS: s.time_busy ? Math.round((now - s.time_busy) / 1000) : null,
      idleAgoS: s.time_idle ? Math.round((now - s.time_idle) / 1000) : null,
      outcome: s.idle_outcome || null,
      topMsg: msgs[0]?.type || null,
      topTool,
    })
  );
} catch (e) {
  console.log(JSON.stringify({ error: String(e) }));
}
