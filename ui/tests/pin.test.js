const test = require("node:test");
const assert = require("node:assert");
const vm = require("node:vm");
const fs = require("node:fs");
const path = require("node:path");

function makeEl() {
  const handlers = {};
  return {
    handlers,
    dataset: {},
    style: {},
    classList: { add() {}, remove() {} },
    addEventListener(type, fn) {
      (handlers[type] = handlers[type] || []).push(fn);
    },
    dispatch(type, ev) {
      for (const fn of handlers[type] || []) fn(ev);
    },
  };
}

function setup({ dpr = 1.5, w = 1000, h = 500 } = {}) {
  const winHandlers = {};
  const docHandlers = {};
  const pin = makeEl();
  const img = makeEl();
  const x = makeEl();
  let pos = { x: 200, y: 300 };
  let size = { width: w, height: h };
  const calls = { setSize: [], setPosition: [], invoke: [] };

  class PhysicalSize {
    constructor(width, height) {
      this.type = "Physical";
      this.width = width;
      this.height = height;
    }
  }
  class PhysicalPosition {
    constructor(px, py) {
      this.type = "Physical";
      this.x = px;
      this.y = py;
    }
  }

  const appWin = {
    async innerSize() {
      return { width: size.width, height: size.height };
    },
    async outerPosition() {
      return { x: pos.x, y: pos.y };
    },
    async setSize(s) {
      calls.setSize.push(s);
      if (s && s.type === "Physical") size = { width: s.width, height: s.height };
      else size = { width: s.width, height: s.height }; // 记录传入值，测试同时断言带 Physical 标签
    },
    async setPosition(p) {
      calls.setPosition.push(p);
      if (p && typeof p.x === "number") pos = { x: p.x, y: p.y };
    },
  };

  const sb = {
    console,
    URLSearchParams,
    location: { search: "?name=shot1.png" },
    devicePixelRatio: dpr,
    setTimeout,
    clearTimeout,
    Promise,
    Math,
    Number,
    String,
    Object,
    Array,
    window: null,
    document: {
      getElementById: (id) => (id === "pin" ? pin : id === "img" ? img : id === "x" ? x : null),
      addEventListener(type, fn) {
        (docHandlers[type] = docHandlers[type] || []).push(fn);
      },
    },
    __TAURI__: {
      core: {
        invoke: async (cmd) => {
          calls.invoke.push(cmd);
          if (cmd === "clip_shot_path") return "C:/shots/shot1.png";
          return undefined;
        },
        convertFileSrc: (p) => "asset://localhost/" + p,
      },
      window: { getCurrentWindow: () => appWin },
      dpi: { PhysicalSize, PhysicalPosition },
    },
    Atoll: { i18n: { apply() {} } },
  };
  sb.window = sb;
  sb.window.addEventListener = (type, fn) => {
    (winHandlers[type] = winHandlers[type] || []).push(fn);
  };
  vm.createContext(sb);
  const file = path.resolve(__dirname, "..", "js", "pin.js");
  vm.runInContext(fs.readFileSync(file, "utf8"), sb, { filename: file });

  const fireWin = (type, ev) => (winHandlers[type] || []).forEach((fn) => fn(ev));
  return { pin, x, winHandlers, docHandlers, calls, fireWin, state: () => ({ pos, size }) };
}

const flush = async () => {
  await new Promise((r) => setTimeout(r, 10));
  await new Promise((r) => setTimeout(r, 10));
};

test("pin：贴图窗口可按鼠标位移拖动，松开鼠标后不再跟随（按 dpr 换算物理像素）", async () => {
  const { pin, fireWin, state } = setup({ dpr: 1.5, w: 1000, h: 500 });
  pin.handlers.mousedown.forEach((fn) => fn({ button: 0, target: pin, screenX: 100, screenY: 50, preventDefault() {} }));
  await flush();
  fireWin("mousemove", { screenX: 140, screenY: 70 }); // CSS 位移 (+40, +20) → 物理 (+60, +30)
  await flush();
  assert.deepEqual(state().pos, { x: 260, y: 330 });

  fireWin("mouseup", {});
  fireWin("mousemove", { screenX: 500, screenY: 500 });
  await flush();
  assert.deepEqual(state().pos, { x: 260, y: 330 }, "mouseup 之后不得继续移动");
});

test("pin：滚轮缩放按像素比例缩放并携带 Physical 标记，不会一步夹到 400px", async () => {
  const { pin, calls } = setup({ dpr: 1.25, w: 1000, h: 500 });
  pin.handlers.wheel.forEach((fn) => fn({ deltaY: -100, clientX: 100, clientY: 50, preventDefault() {} }));
  await flush();
  // dpr=1.25、1000px 宽：放大 8% 应为 1080px（物理像素），绝不能夹成 400px
  assert.equal(calls.setSize.length, 1);
  assert.equal(calls.setSize[0].width, 1080);
});

test("pin：滚轮放大 8% 得到 1080px 宽（PhysicalSize），且中心点随光标锚点移动", async () => {
  const { pin, calls } = setup({ dpr: 2, w: 1000, h: 500 });
  pin.handlers.wheel.forEach((fn) => fn({ deltaY: -100, clientX: 100, clientY: 50, shiftKey: false, preventDefault() {} }));
  await flush();
  assert.equal(calls.setSize.length, 1);
  assert.equal(calls.setSize[0].type, "Physical");
  assert.equal(calls.setSize[0].width, 1080);
  assert.equal(calls.setSize[0].height, 540);
  // ratio=1.08, lx=100*2=200, ly=50*2=100；新位置 pos.x - lx*(ratio-1)
  assert.equal(calls.setPosition[0].type, "Physical");
  assert.equal(calls.setPosition[0].x, Math.round(200 - 200 * 0.08));
  assert.equal(calls.setPosition[0].y, Math.round(300 - 100 * 0.08));
});
