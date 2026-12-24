const test = require("node:test");
const assert = require("node:assert");
const { makeSandbox, load } = require("./helpers/load.js");

test("AtollUtil：esc / relTime / attrUrl", () => {
  const sb = makeSandbox();
  load(sb, "js/shared/util.js");
  const U = sb.AtollUtil;
  assert.equal(U.esc("<b>&'"), "&lt;b&gt;&amp;&#39;");
  assert.equal(U.relTime(Date.now()), "刚刚");
  assert.equal(U.relTime(Date.now() - 3600e3), "1 小时前");
  assert.equal(U.relTime(0), "");
  assert.equal(U.attrUrl("javascript:alert(1)"), "");
  assert.equal(U.attrUrl("assets/weather/sunny.png"), "assets/weather/sunny.png");
  const logo = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUg==";
  assert.equal(U.attrUrl(logo), logo);
  assert.equal(U.attrUrl("data:text/html,x"), "");
});

test("AtollUtil：safeUrl 供 img.src 属性赋值，不做实体转义；控制字符先剔除", () => {
  const sb = makeSandbox();
  load(sb, "js/shared/util.js");
  const U = sb.AtollUtil;
  // safeUrl 保留原始 & 等字符（属性赋值口径，不做 &amp; 转义）
  assert.equal(U.safeUrl("https://x/y?a=1&b=2"), "https://x/y?a=1&b=2");
  // 同 URL 走 attrUrl 仍会把 & 转成 &amp;（innerHTML 属性口径）
  assert.equal(U.attrUrl("https://x/y?a=1&b=2"), "https://x/y?a=1&amp;b=2");
  // ASCII 控制字符（含 \u007f DEL）在协议检查前剔除
  assert.equal(U.safeUrl("https://x/\u0000y"), "https://x/y");
  assert.equal(U.attrUrl("https://x/\u001fy"), "https://x/y");
  assert.equal(U.safeUrl("https://x/\u007fz"), "https://x/z");
  // 嵌控制字符试图绕过 javascript: 协议，剔除后仍被拦截
  assert.equal(U.safeUrl("java\u0000script:alert(1)"), "");
  assert.equal(U.attrUrl("java\u0000script:alert(1)"), "");
});
