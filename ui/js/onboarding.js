// 首次启动引导：扫描 Agent → 选城市 → 选停靠边 / 开机自启 → 完成
(() => {
  const invoke = (cmd, args) => window.__TAURI__.core.invoke(cmd, args || {});
  const $ = (s) => document.querySelector(s);

  const CITIES = [
    ["塔城", 46.75, 82.98],
    ["乌鲁木齐", 43.83, 87.62],
    ["北京", 39.9, 116.41],
    ["上海", 31.23, 121.47],
    ["广州", 23.13, 113.26],
    ["深圳", 22.54, 114.06],
    ["杭州", 30.27, 120.15],
    ["成都", 30.57, 104.07],
    ["重庆", 29.56, 106.55],
    ["西安", 34.34, 108.94],
    ["武汉", 30.59, 114.31],
    ["南京", 32.06, 118.8],
    ["天津", 39.08, 117.2],
    ["苏州", 31.3, 120.58],
    ["郑州", 34.75, 113.62],
    ["长沙", 28.23, 112.94],
    ["沈阳", 41.8, 123.43],
    ["哈尔滨", 45.8, 126.53],
    ["青岛", 36.07, 120.38],
    ["昆明", 25.04, 102.71],
    ["厦门", 24.48, 118.09],
    ["海口", 20.04, 110.34],
  ];

  let edge = "top";
  let cityIdx = 0;

  // 城市下拉
  const sel = $("#obCity");
  sel.innerHTML = CITIES.map(([n], i) => `<option value="${i}">${n}</option>`).join("");
  sel.addEventListener("change", () => {
    cityIdx = Number(sel.value) || 0;
    $("#obCityMsg").textContent = `已选：${CITIES[cityIdx][0]}`;
  });
  $("#obCityMsg").textContent = `已选：${CITIES[0][0]}`;

  // 停靠边
  function pickEdge(e) {
    edge = e;
    document.querySelectorAll(".ob-edge").forEach((b) => b.classList.toggle("on", b.dataset.edge === e));
  }
  document.querySelectorAll(".ob-edge").forEach((b) => {
    b.addEventListener("click", () => pickEdge(b.dataset.edge));
  });
  pickEdge("top");

  // 扫描 Agent
  async function scan() {
    const box = $("#obAgents");
    try {
      const rows = (await invoke("onboarding_scan")) || [];
      const found = rows.filter((r) => r.found);
      $("#obScanSub").textContent = found.length
        ? `发现 ${found.length} 个已装好的 Agent，Atoll 会自动接管它们的运行状态。`
        : "没检测到常见 Agent（不影响使用，可稍后在设置里查看）。";
      box.innerHTML = rows
        .map(
          (r) =>
            `<span class="ob-ag ${r.found ? "found" : "miss"}" title="${r.path || r.app}"><i>${r.letter || "?"}</i>${r.app}${
              r.running ? "<em>运行中</em>" : r.found ? "" : "<em>未安装</em>"
            }</span>`
        )
        .join("");
    } catch (e) {
      $("#obScanSub").textContent = `扫描失败：${e}`;
      box.innerHTML = "";
    }
  }

  // 稍后：不标记完成，下次启动再提示
  $("#obLater").addEventListener("click", async () => {
    try {
      await invoke("onboarding_close");
    } catch (_) {}
  });

  // 完成
  const doneBtn = $("#obDone");
  doneBtn.addEventListener("click", async () => {
    const [city, lat, lon] = CITIES[cityIdx];
    const autostart = !!$("#obAuto").checked;
    $("#obErr").textContent = "";
    doneBtn.disabled = true;
    doneBtn.textContent = "正在应用…";
    try {
      await invoke("onboarding_finish", { city, lat, lon, edge, autostart });
    } catch (e) {
      $("#obErr").textContent = `保存失败：${e}`;
      doneBtn.disabled = false;
      doneBtn.textContent = "完成，开始使用";
    }
  });

  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") $("#obLater").click();
    if (e.key === "Enter" && !doneBtn.disabled && document.activeElement !== sel) doneBtn.click();
  });

  scan();
})();