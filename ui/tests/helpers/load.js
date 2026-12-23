/* vm 加载辅助：在隔离上下文里按浏览器口径加载 ui/js 下的闭包脚本 */
const vm = require("node:vm");
const fs = require("node:fs");
const path = require("node:path");

const UI_ROOT = path.resolve(__dirname, "..", "..");

function makeSandbox(extra = {}) {
  const sb = {
    console,
    setTimeout,
    clearTimeout,
    setInterval,
    clearInterval,
    URLSearchParams,
    Math,
    JSON,
    String,
    Number,
    Array,
    Object,
    Map,
    Set,
    Promise,
    Error,
    Date,
    RegExp,
    Symbol,
    isFinite,
    parseFloat,
    parseInt,
  };
  sb.window = sb;
  sb.Atoll = {};
  sb.navigator = { language: "zh-CN" };
  sb.document = {
    documentElement: { dataset: {}, style: {}, lang: "" },
    querySelectorAll: () => [],
    getElementById: () => null,
  };
  sb.__TAURI__ = undefined;
  Object.assign(sb, extra);
  vm.createContext(sb);
  return sb;
}

function load(sb, relFile) {
  const file = path.join(UI_ROOT, relFile);
  const code = fs.readFileSync(file, "utf8");
  vm.runInContext(code, sb, { filename: file });
  return sb.Atoll;
}

/** 给内核脚本补一套假桥：invoke / listen / log 均为空实现 */
function fakeBridge(I, { invoke, listen } = {}) {
  I.log = () => {};
  I.invoke = invoke || (async () => undefined);
  I.listen = listen || (async () => () => {});
}

module.exports = { makeSandbox, load, fakeBridge, UI_ROOT };
