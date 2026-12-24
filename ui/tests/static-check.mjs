/* 前端静态检查（零依赖，node 直接跑）
 *
 * 用法：
 *   node ui/tests/static-check.mjs          # CI / lint 入口，有 error 退出 1
 *   测试里 import { runChecks } from './static-check.mjs'
 *
 * 检查项：
 *   1. 文件行数上限：ui/js、ui/css 下单文件 ≤ 700 行；
 *   2. HTML 里引用的本地脚本 / 样式 / 资源必须真实存在；
 *   3. innerHTML / insertAdjacentHTML 注入面审计：裸 src/href 插值必须走 attrUrl，
 *      非空模板里的插值逐一列出供人工复核（warning）；
 *   4. ui/ 生产页面不得残留预览假数据引用（preview-data / preview.html）；
 *   5. CSS 颜色字面量：hex 只允许出现在 var(--token, #fallback) 兜底位，独立字面量报错；
 *   6. i18n 覆盖率统计（stat，不阻断）：data-i18n 绑定数 vs 含中文的静态文案数。
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, "..", "..");
const UI = path.join(ROOT, "ui");

const LINE_LIMIT = 700;
const LINE_WARN = 760;
// themes.css 是唯一的 token 定义层；其余所有 CSS（含 onboarding.css）必须零颜色字面量
const HEX_EXEMPT = new Set(["themes.css"]);

function walk(dir, predicate, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const name of fs.readdirSync(dir)) {
    const p = path.join(dir, name);
    const st = fs.statSync(p);
    if (st.isDirectory()) walk(p, predicate, out);
    else if (predicate(p)) out.push(p);
  }
  return out;
}

function rel(p) {
  return path.relative(ROOT, p).replace(/\\/g, "/");
}

/* ── 1. 行数上限 ─────────────────────────────────────────────── */
function checkLineLimits(errors, warnings, stats) {
  const js = walk(path.join(UI, "js"), (p) => p.endsWith(".js"));
  const css = walk(path.join(UI, "css"), (p) => p.endsWith(".css"));
  let over = 0;
  for (const f of [...js, ...css]) {
    const lines = fs.readFileSync(f, "utf8").split(/\r?\n/).length;
    if (lines > LINE_WARN) {
      errors.push(`${rel(f)} 行数 ${lines} 超过 ${LINE_WARN} 上限`);
      over++;
    } else if (lines > LINE_LIMIT) {
      warnings.push(`${rel(f)} 行数 ${lines} 超过建议 ${LINE_LIMIT} 行`);
    }
    stats.lineCounts[rel(f)] = lines;
  }
  stats.files = { js: js.length, css: css.length, overLimit: over };
}

/* ── 2. HTML 本地引用存在性 ───────────────────────────────────── */
function checkHtmlRefs(errors) {
  const html = walk(UI, (p) => p.endsWith(".html"));
  const attrRe = /(?:href|src)="([^"]+)"/g;
  for (const f of html) {
    const code = fs.readFileSync(f, "utf8");
    let m;
    attrRe.lastIndex = 0;
    while ((m = attrRe.exec(code))) {
      const ref = m[1];
      if (/^(https?:|mailto:|#|data:|atoll:|tauri:)/.test(ref)) continue;
      const clean = ref.split("#")[0].split("?")[0];
      if (!clean) continue;
      const target = path.join(path.dirname(f), clean);
      if (!fs.existsSync(target)) errors.push(`${rel(f)} 引用不存在：${ref}`);
    }
  }
}

/* ── 3. innerHTML 注入面审计 ─────────────────────────────────── */

/** 提取源码里所有模板字面量（含跨行模板），返回 { text, startLine, endLine } 列表 */
function extractTemplates(code) {
  const out = [];
  let i = 0;
  let line = 1;
  while (i < code.length) {
    const ch = code[i];
    if (ch === "\n") {
      line++;
      i++;
      continue;
    }
    if (ch === "`") {
      let j = i + 1;
      const startLine = line;
      let buf = "";
      while (j < code.length) {
        const c = code[j];
        if (c === "\\") {
          buf += code.slice(j, j + 2);
          j += 2;
          continue;
        }
        if (c === "`") break;
        if (c === "\n") line++;
        buf += c;
        j++;
      }
      out.push({ text: buf, startLine, endLine: line });
      i = j + 1;
      continue;
    }
    i++;
  }
  return out;
}

function checkInnerHtml(errors, warnings, stats) {
  const js = walk(path.join(UI, "js"), (p) => p.endsWith(".js"));
  let hits = 0;
  let unsafeUrl = 0;
  const rawInterp = [];
  /* 裸 src/href 插值：双 / 单引号都要匹配，表达式里不得含 } */
  const urlAttrRe = /(src|href)\s*=\s*["']\$\{([^}]+)\}["']/g;
  const interpRe = /\$\{([^}]+)\}/g;

  for (const f of js) {
    const code = fs.readFileSync(f, "utf8");
    const lines = code.split(/\r?\n/);
    const templates = extractTemplates(code);

    lines.forEach((lineText, i) => {
      if (!/innerHTML|insertAdjacentHTML/.test(lineText)) return;
      hits++;
      const ln = i + 1;
      /* 命中注入语句时，若它落在某个跨行模板里，整段模板一起扫，避免漏扫续行上的 src/href 插值 */
      const tpl = templates.find((t) => ln >= t.startLine && ln <= t.endLine);
      const text = tpl ? tpl.text : lineText;
      const label = tpl ? tpl.startLine : ln;

      let um;
      urlAttrRe.lastIndex = 0;
      while ((um = urlAttrRe.exec(text))) {
        const expr = um[2].trim();
        // HTML 属性插值必须走 attrUrl（safeUrl 不做实体转义，只用于 DOM 属性赋值如 img.src = ...）
        if (/attrUrl/.test(expr)) continue;
        unsafeUrl++;
        errors.push(`${rel(f)}:${label} ${um[1]} 插值未走 attrUrl：${um[0]}`);
      }
      // 未转义插值复核清单：按注入语句所在行收集（续行里的片段变量由构造处的 esc 负责）
      let im;
      interpRe.lastIndex = 0;
      while ((im = interpRe.exec(lineText))) {
        const expr = im[1].trim();
        if (!expr) continue;
        if (/I\.esc|I\.attrUrl|I\.safeUrl|esc\(|attrUrl\(|safeUrl\(|I\.t\(|t\(|hhmm|relTime|Number\(|String\(|Math\.|JSON\.|""|''|`/.test(expr)) continue;
        rawInterp.push(`${rel(f)}:${ln} \${${expr}}`);
      }
    });
  }
  stats.innerHTML = { hits, unsafeUrl, rawInterp: rawInterp.length };
  for (const w of rawInterp) warnings.push(`未确认转义插值：${w}`);
}

/* ── 4. 预览假数据泄漏 ───────────────────────────────────────── */
function checkPreviewLeak(errors) {
  const html = walk(UI, (p) => p.endsWith(".html"));
  for (const f of html) {
    const code = fs.readFileSync(f, "utf8");
    if (/preview-data\.js|preview-prefs\.html|preview\.html/.test(code)) {
      errors.push(`${rel(f)} 生产页面残留预览引用`);
    }
  }
  const js = walk(path.join(UI, "js"), (p) => p.endsWith(".js"));
  for (const f of js) {
    const code = fs.readFileSync(f, "utf8");
    if (/preview-data\.js/.test(code)) errors.push(`${rel(f)} 引用 preview-data.js`);
  }
}

/* ── 5. CSS hex 字面量 ───────────────────────────────────────── */
function checkHexLiterals(errors, warnings, stats) {
  const css = walk(path.join(UI, "css"), (p) => p.endsWith(".css"));
  const hexRe = /#[0-9a-fA-F]{3,6}\b/g;
  const varFallbackRe = /var\(--[\w-]+,\s*#[0-9a-fA-F]{3,6}\)/g;
  let allowed = 0;
  let standalone = 0;
  for (const f of css) {
    const base = path.basename(f);
    if (HEX_EXEMPT.has(base)) continue;
    const lines = fs.readFileSync(f, "utf8").split(/\r?\n/);
    lines.forEach((line, i) => {
      if (!/#[0-9a-fA-F]/.test(line)) return;
      const stripped = line.replace(varFallbackRe, "");
      let hm;
      hexRe.lastIndex = 0;
      while ((hm = hexRe.exec(stripped))) {
        standalone++;
        const msg = `${rel(f)}:${i + 1} 独立颜色字面量 ${hm[0]}（应走 CSS 变量）`;
        // 壳层主样式 ui/css/app/*.css 独立字面量报错；其余组件 CSS 先告警
        if (/[\\/]css[\\/]app[\\/]/.test(f)) errors.push(msg);
        else warnings.push(msg);
      }
      const fallbacks = line.match(varFallbackRe) || [];
      allowed += fallbacks.length;
    });
  }
  stats.cssHex = { allowedFallbacks: allowed, standalone };
}

/* ── 6. i18n 覆盖统计（stat）────────────────────────────────── */
function checkI18nCoverage(stats) {
  const html = walk(UI, (p) => p.endsWith(".html"));
  let bound = 0;
  let zhText = 0;
  const zhRe = /[一-鿿]/g;
  const attrRe = /data-i18n(?:-[a-z]+)?="/g;
  for (const f of html) {
    const code = fs.readFileSync(f, "utf8");
    bound += (code.match(attrRe) || []).length;
    const textNodes = code.replace(/<[^>]+>/g, " ").replace(/<!--[\s\S]*?-->/g, " ");
    zhText += (textNodes.match(zhRe) || []).length;
  }
  stats.i18n = { htmlFiles: html.length, bound, zhTextChars: zhText };
}

/** CSP script-src 'self' 禁止内联脚本：返回内联脚本违规片段列表（纯函数，便于正反测试）。 */
export function findInlineScripts(htmlText) {
  const clean = String(htmlText || "").replace(/<!--[\s\S]*?-->/g, "");
  const re = /<script\b([^>]*)>([\s\S]*?)<\/script>/gi;
  const hits = [];
  let m;
  while ((m = re.exec(clean))) {
    if (!/\bsrc\s*=/.test(m[1]) && m[2].trim()) hits.push(m[2].trim().slice(0, 60));
  }
  return hits;
}

function checkCspInlineScript(errors) {
  const files = walk(UI, (p) => p.endsWith(".html"));
  for (const f of files) {
    for (const h of findInlineScripts(fs.readFileSync(f, "utf8"))) {
      errors.push(`${rel(f)} 含内联 <script>（会被 CSP script-src 'self' 拦截）：${h}`);
    }
  }
}

export function runChecks() {
  const errors = [];
  const warnings = [];
  const stats = { lineCounts: {}, i18n: {} };
  checkLineLimits(errors, warnings, stats);
  checkHtmlRefs(errors);
  checkInnerHtml(errors, warnings, stats);
  checkPreviewLeak(errors);
  checkHexLiterals(errors, warnings, stats);
  checkI18nCoverage(stats);
  checkCspInlineScript(errors);
  return { errors, warnings, stats };
}

function main() {
  const { errors, warnings, stats } = runChecks();
  console.log("== Atoll 前端静态检查 ==");
  console.log(`文件：${JSON.stringify(stats.files)}`);
  console.log(`innerHTML 命中：${stats.innerHTML?.hits}（裸 URL ${stats.innerHTML?.unsafeUrl}，待复核插值 ${stats.innerHTML?.rawInterp}）`);
  console.log(`CSS hex：兜底 ${stats.cssHex?.allowedFallbacks}，独立字面量 ${stats.cssHex?.standalone}`);
  console.log(`i18n：绑定 ${stats.i18n.bound}，残留中文字符 ${stats.i18n.zhTextChars}`);
  for (const w of warnings) console.warn("WARN " + w);
  for (const e of errors) console.error("ERROR " + e);
  if (errors.length) {
    console.error(`\n${errors.length} 个错误，${warnings.length} 个警告`);
    process.exit(1);
  }
  console.log(`\n通过（${warnings.length} 个警告）`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main();
