/* 一次性：把 ui/css/app.css 按注释区段切到 ui/css/app/*.css（产物无构建步骤） */
const fs = require("node:fs");
const path = require("node:path");

const ROOT = path.resolve(__dirname, "..");
const appCss = path.join(ROOT, "ui", "css", "app.css");
const outDir = path.join(ROOT, "ui", "css", "app");
fs.mkdirSync(outDir, { recursive: true });

const lines = fs.readFileSync(appCss, "utf8").split(/\r?\n/);
const slice = (a, b) => lines.slice(a - 1, b).join("\n");

const groups = [
  ["base.css", [[1, 525]]],
  ["panel.css", [[526, 753]]],
  ["agent.css", [[754, 923], [3019, 3288]]],
  ["weather.css", [[924, 1278]]],
  ["calendar.css", [[1279, 1626]]],
  ["quota-page.css", [[1627, 1818]]],
  ["bar-extras.css", [[1819, 1851]]],
  ["clipboard.css", [[1852, 2078]]],
  ["search-shot.css", [[2079, 2533]]],
  ["frame.css", [[2534, 2740]]],
  ["rail.css", [[2741, 3018]]],
];

for (const [name, ranges] of groups) {
  const body = ranges.map(([a, b]) => slice(a, b)).join("\n\n");
  const header = `/* app.css 拆分产物 · ${name}（由 dev/split-css.cjs 生成，顺序见 index.html） */\n`;
  fs.writeFileSync(path.join(outDir, name), header + body + "\n");
  console.log(name, body.split("\n").length, "行");
}

fs.unlinkSync(appCss);
console.log("app.css 已删除");
