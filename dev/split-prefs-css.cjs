/* 一次性：把 ui/css/prefs.css 切到 ui/css/prefs/*.css */
const fs = require("node:fs");
const path = require("node:path");

const ROOT = path.resolve(__dirname, "..");
const src = path.join(ROOT, "ui", "css", "prefs.css");
const outDir = path.join(ROOT, "ui", "css", "prefs");
fs.mkdirSync(outDir, { recursive: true });

const lines = fs.readFileSync(src, "utf8").split(/\r?\n/);
const slice = (a, b) => lines.slice(a - 1, b).join("\n");

const groups = [
  ["prefs-shell.css", [[1, 234]]],
  ["prefs-controls.css", [[235, 479]]],
  ["prefs-pages.css", [[480, 853]]],
];

for (const [name, ranges] of groups) {
  const body = ranges.map(([a, b]) => slice(a, b)).join("\n\n");
  const header = `/* prefs.css 拆分产物 · ${name}（顺序见 prefs.html） */\n`;
  fs.writeFileSync(path.join(outDir, name), header + body + "\n");
  console.log(name, body.split("\n").length, "行");
}
fs.unlinkSync(src);
console.log("prefs.css 已删除");
