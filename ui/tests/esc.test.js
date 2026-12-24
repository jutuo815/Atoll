const test = require("node:test");
const assert = require("node:assert");
const { makeSandbox, load } = require("./helpers/load.js");

test("esc：转义 & < > \" '", () => {
  const sb = makeSandbox();
  const I = load(sb, "js/core/ns.js");
  assert.equal(I.esc(`<a href="x">&'"`), "&lt;a href=&quot;x&quot;&gt;&amp;&#39;&quot;");
});

test("attrUrl：拦截 javascript:/vbscript:/data:，常规 URL 转义", () => {
  const sb = makeSandbox();
  const I = load(sb, "js/core/ns.js");
  assert.equal(I.attrUrl("javascript:alert(1)"), "");
  assert.equal(I.attrUrl("vbscript:msgbox(1)"), "");
  assert.equal(I.attrUrl("data:text/html,x"), "");
  assert.equal(I.attrUrl("  https://x/y.png?a=1&b=2"), "https://x/y.png?a=1&amp;b=2");
});

test("attrUrl：放行 Agent logo 的位图 data:image/png;base64，其余 data: 仍拦截", () => {
  const sb = makeSandbox();
  const I = load(sb, "js/core/ns.js");
  const logo = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUg==";
  assert.equal(I.attrUrl(logo), logo);
  assert.equal(I.attrUrl("data:image/svg+xml;base64,PHN2Zz4="), "");
  assert.equal(I.attrUrl("data:text/html;base64,PHNjcmlwdD4="), "");
});

test("I.safeUrl：属性赋值口径不实体转义，控制字符剔除后拦截危险协议", () => {
  const sb = makeSandbox();
  const I = load(sb, "js/core/ns.js");
  assert.equal(I.safeUrl("https://x/y?a=1&b=2"), "https://x/y?a=1&b=2");
  assert.equal(I.safeUrl("https://x/\u0000y"), "https://x/y");
  assert.equal(I.safeUrl("java\u0000script:alert(1)"), "");
  assert.equal(I.attrUrl("https://x/\u001fy"), "https://x/y");
});
