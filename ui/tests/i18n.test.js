const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");
const { makeSandbox, load } = require("./helpers/load.js");

function setup() {
  const sb = makeSandbox();
  sb.Atoll.cfg = undefined;
  const I = load(sb, "js/core/i18n.js");
  return I;
}

test("i18n：默认中文词典命中", () => {
  const I = setup();
  assert.equal(I.t("app.title"), "Atoll 设置");
});

test("i18n：切英文命中 EN 词典", () => {
  const I = setup();
  I.i18n.set("en");
  assert.equal(I.t("app.title"), "Atoll Settings");
  assert.equal(I.i18n.lang(), "en");
});

test("i18n：插值与缺键回落", () => {
  const I = setup();
  assert.equal(I.t("set.quota.saved"), "已配置 ••••••（留空不改）");
  assert.equal(I.t("no.such.key"), "no.such.key");
  assert.equal(I.t("btn.save", {}), "保存");
});

test("i18n：ZH / EN 词典键集对齐（无缺漏 / 多余）", () => {
  const src = fs.readFileSync(path.join(__dirname, "..", "js", "core", "i18n.js"), "utf8");
  const blocks = src.split(/const (ZH|EN) =/).slice(1);
  const keys = (s) => {
    const o = {};
    const re = /"([^"]+)":/g;
    let m;
    while ((m = re.exec(s))) o[m[1]] = 1;
    return o;
  };
  const zh = keys(blocks[1]);
  const en = keys(blocks[3]);
  const missingEn = Object.keys(zh).filter((k) => !en[k]);
  const extraEn = Object.keys(en).filter((k) => !zh[k]);
  assert.deepEqual(missingEn, [], `EN 缺键：${missingEn.join(", ")}`);
  assert.deepEqual(extraEn, [], `EN 多余键：${extraEn.join(", ")}`);
});
