const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");
const { makeSandbox, load } = require("./helpers/load.js");

const UI = path.join(__dirname, "..");
const read = (rel) => fs.readFileSync(path.join(UI, rel), "utf8");

test("win-sync：syncFromConfig 按配置落主题并同步语言", async () => {
  const sb = makeSandbox();
  sb.document = {
    documentElement: { dataset: {} },
    querySelectorAll: () => [],
  };
  const I = load(sb, "js/core/ns.js");
  const applied = [];
  I.i18n = {
    set(lang) {
      applied.push(["lang", lang]);
      return lang;
    },
    apply() {
      applied.push(["apply"]);
    },
  };
  I.cfg = {
    async load() {},
    get: () => ({ theme: "ink", ui: { lang: "en" } }),
  };
  load(sb, "js/shared/win-sync.js");
  assert.equal(typeof sb.AtollWinSync.boot, "function");
  await sb.AtollWinSync.syncFromConfig();
  assert.equal(sb.document.documentElement.dataset.theme, "ink");
  assert.ok(applied.some(([k, v]) => k === "lang" && v === "en"), "语言按配置切换");
  assert.ok(applied.some(([k]) => k === "apply"), "重扫当前 DOM");
});

test("win-sync：读不到配置时跟随系统主题，不抛错", async () => {
  const sb = makeSandbox();
  sb.document = { documentElement: { dataset: {} }, querySelectorAll: () => [] };
  load(sb, "js/core/ns.js");
  load(sb, "js/shared/win-sync.js");
  await sb.AtollWinSync.syncFromConfig();
  assert.ok(["ink", "porcelain"].includes(sb.document.documentElement.dataset.theme));
});

test("stash：sideSeq 竞态防护 + 64 条 FIFO 缩略图上限 + img.src 走 safeUrl / HTML 属性走 attrUrl", () => {
  const code = read("js/stash.js");
  assert.match(code, /let sideSeq = 0/);
  assert.match(code, /seq !== sideSeq \|\| items\[sel\] !== it/);
  assert.match(code, /THUMB_CACHE_MAX = 64/);
  assert.ok(/img\.src\s*=\s*window\.AtollUtil\.safeUrl\(url\)/.test(code), "DOM img.src 属性赋值走 safeUrl");
  assert.ok(/src="\$\{window\.AtollUtil\.attrUrl\(url\)\}"/.test(code), "HTML 模板 src 属性插值走 attrUrl");
});

test("五个独立窗 HTML 均引入 win-sync.js", () => {
  for (const f of ["stash.html", "search.html", "clipbar.html", "pin.html", "onboarding.html"]) {
    assert.ok(read(f).includes("js/shared/win-sync.js"), `${f} 已引入 win-sync`);
  }
});

test("agents-actions：UIA 差分前 persistFormInputs，回填只走白名单字段", () => {
  const code = read("js/prefs/agents-actions.js");
  assert.match(code, /persistFormInputs\(\)/);
  const m = code.match(/const UIA_MERGE_KEYS = \[([\s\S]*?)\];/);
  assert.ok(m, "UIA 合并白名单常量存在");
  for (const k of ["id", "app", "process", "brand_color", "icon_path", "icon_data_url"]) {
    assert.ok(!m[1].includes(`"${k}"`), `${k} 不在 UIA 合并白名单`);
  }
  for (const k of ["busy", "wait", "busy_match", "wait_ids", "region", "scan_limit"]) {
    assert.ok(m[1].includes(`"${k}"`), `${k} 在 UIA 合并白名单`);
  }
});
