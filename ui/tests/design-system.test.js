const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const UI_DIR = path.resolve(__dirname, "..");
const CSS_DIR = path.join(UI_DIR, "css");
const THEMES_PATH = path.join(CSS_DIR, "themes.css");

function walkCss(dir, out = []) {
  for (const name of fs.readdirSync(dir)) {
    const p = path.join(dir, name);
    const st = fs.statSync(p);
    if (st.isDirectory()) walkCss(p, out);
    else if (p.endsWith(".css")) out.push(p);
  }
  return out;
}

function parseThemeBlock(css, themeName) {
  const re = new RegExp(`\\[data-theme="${themeName}"\\]\\s*\\{([\\s\\S]*?)\\n\\}`);
  const m = css.match(re);
  assert.ok(m, `theme block [data-theme="${themeName}"] exists`);
  const vars = {};
  const varRe = /(--[\w-]+)\s*:\s*([^;]+);/g;
  let vm;
  while ((vm = varRe.exec(m[1]))) {
    vars[vm[1]] = vm[2].trim();
  }
  return vars;
}

function parseColor(raw) {
  const s = raw.trim();
  if (/^#[0-9a-fA-F]{6}$/.test(s)) {
    return [
      parseInt(s.slice(1, 3), 16),
      parseInt(s.slice(3, 5), 16),
      parseInt(s.slice(5, 7), 16),
      1,
    ];
  }
  const rgba = s.match(/^rgba?\(\s*([\d.]+)\s*,\s*([\d.]+)\s*,\s*([\d.]+)(?:\s*,\s*([\d.]+))?\s*\)$/);
  if (rgba) {
    return [Number(rgba[1]), Number(rgba[2]), Number(rgba[3]), rgba[4] !== undefined ? Number(rgba[4]) : 1];
  }
  throw new Error(`Unsupported color token format: ${raw}`);
}

function composite(fg, bg) {
  const a = fg[3];
  return [
    Math.round(fg[0] * a + bg[0] * (1 - a)),
    Math.round(fg[1] * a + bg[1] * (1 - a)),
    Math.round(fg[2] * a + bg[2] * (1 - a)),
    1,
  ];
}

function srgbToLin(c) {
  const v = c / 255;
  return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
}

function relLum([r, g, b]) {
  return 0.2126 * srgbToLin(r) + 0.7152 * srgbToLin(g) + 0.0722 * srgbToLin(b);
}

function contrastRatio(c1, c2) {
  const l1 = relLum(c1);
  const l2 = relLum(c2);
  return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
}

test("design-system：三套主题文字与状态色满足 WCAG AA (>= 4.5:1)", () => {
  const css = fs.readFileSync(THEMES_PATH, "utf8");
  const baseBackdrop = [0, 0, 0, 1];
  for (const themeName of ["ink", "porcelain", "aurora"]) {
    const vars = parseThemeBlock(css, themeName);
    const s0Raw = parseColor(vars["--surface-0"]);
    const s0 = s0Raw[3] < 1 ? composite(s0Raw, baseBackdrop) : s0Raw;
    const s1Raw = parseColor(vars["--surface-1"]);
    const s1 = s1Raw[3] < 1 ? composite(s1Raw, s0) : s1Raw;
    const s2Raw = parseColor(vars["--surface-2"]);
    const s2 = s2Raw[3] < 1 ? composite(s2Raw, s0) : s2Raw;

    for (const txt of ["--t1", "--t2", "--t3"]) {
      const c = parseColor(vars[txt]);
      for (const [label, bg] of [["s0", s0], ["s1", s1], ["s2", s2]]) {
        const r = contrastRatio(c, bg);
        assert.ok(r >= 4.5, `${themeName} ${txt} on ${label} contrast ${r.toFixed(2)}:1 < 4.5:1`);
      }
    }

    for (const st of ["--st-run", "--st-wait", "--st-err", "--st-idle"]) {
      const c = parseColor(vars[st]);
      const r = contrastRatio(c, s1);
      assert.ok(r >= 4.5, `${themeName} ${st} on s1 contrast ${r.toFixed(2)}:1 < 4.5:1`);
    }

    const accentRatio = contrastRatio(parseColor(vars["--accent"]), parseColor(vars["--on-accent"]));
    assert.ok(accentRatio >= 4.5, `${themeName} --accent/--on-accent contrast ${accentRatio.toFixed(2)}:1 < 4.5:1`);
  }
});

test("design-system：themes.css 包含全局 focus-visible 与 prefers-reduced-motion 基线", () => {
  const css = fs.readFileSync(THEMES_PATH, "utf8");
  assert.match(css, /:focus-visible\s*\{/, "themes.css defines global :focus-visible outline");
  assert.match(css, /@media\s*\(\s*prefers-reduced-motion:\s*reduce\s*\)/, "themes.css defines global reduced-motion rule");
});

test("design-system：ui/css 下无小数像素字号碎片（10.5/11.5/12.5/13.5px）", () => {
  const bad = [];
  const re = /font-size\s*:\s*(?:10\.5|11\.5|12\.5|13\.5)px\b/g;
  for (const file of walkCss(CSS_DIR)) {
    const css = fs.readFileSync(file, "utf8");
    const hits = css.match(re);
    if (hits) bad.push(`${path.relative(UI_DIR, file)}: ${hits.join(", ")}`);
  }
  assert.deepEqual(bad, [], `发现小数像素字号碎片：\n${bad.join("\n")}`);
});

test("design-system：pin.css 关闭按钮不再使用白底白字（--shell-elevated + --on-deep）", () => {
  const css = fs.readFileSync(path.join(CSS_DIR, "pin.css"), "utf8");
  const rule = css.match(/#x\s*\{([\s\S]*?)\}/);
  assert.ok(rule, "#x rule exists in pin.css");
  const pairsLightOnLight =
    /background\s*:\s*var\(--shell-elevated\)/.test(rule[1]) &&
    /color\s*:\s*var\(--on-deep\)/.test(rule[1]);
  assert.equal(pairsLightOnLight, false, "#x must not pair --shell-elevated with --on-deep");
});
