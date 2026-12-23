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
