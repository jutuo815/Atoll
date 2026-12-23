const test = require("node:test");
const assert = require("node:assert");

test("静态检查：无错误（行数 / 引用 / 注入面 / 泄漏 / hex / 引用完整性）", async () => {
  const { runChecks } = await import("./static-check.mjs");
  const { errors, warnings, stats } = runChecks();
  assert.deepEqual(errors, [], errors.join("\n"));
  console.log("stats:", JSON.stringify(stats, null, 2));
  console.log("warnings:", warnings.length);
});

test("静态检查 oracle 正反测试：内联 script 被识别，外链 script 与空标签不误报", async () => {
  const { findInlineScripts } = await import("./static-check.mjs");
  assert.equal(findInlineScripts('<script src="js/a.js"></script>').length, 0);
  assert.equal(findInlineScripts("<!-- <script>evil()</script> -->").length, 0);
  assert.equal(findInlineScripts("<script>Atoll.i18n.apply(document);</script>").length, 1);
});
