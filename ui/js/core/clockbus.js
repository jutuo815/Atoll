/* 全局时钟总线：整个岛上只有一个 1s 定时器
 *
 * 规则（§9.2）：窗口不可见就停，不空转重绘；恢复可见重新对齐。
 * 模块要秒级更新就 subscribe，别自己 setInterval。
 */
(function (I) {
  const subs = new Set();
  let timer = 0;

  function beat() {
    const now = new Date();
    for (const fn of subs) {
      try {
        fn(now);
      } catch (e) {
        I.log(`tick 异常 ${e && e.message}`);
      }
    }
  }

  function start() {
    if (timer) return;
    beat();
    // 对齐到整秒，秒针不飘
    timer = setTimeout(() => {
      timer = 0;
      start();
    }, 1000 - (Date.now() % 1000));
  }

  function stop() {
    if (!timer) return;
    clearTimeout(timer);
    timer = 0;
  }

  document.addEventListener("visibilitychange", () => {
    if (document.hidden) {
      stop();
      I.log("clockbus pause（窗口不可见）");
    } else if (subs.size > 0) {
      start();
      I.log("clockbus resume");
    }
  });

  I.clock = {
    subscribe(fn) {
      subs.add(fn);
      if (subs.size === 1) start();
      return () => {
        subs.delete(fn);
        if (subs.size === 0) stop();
      };
    },
    running: () => !!timer,
  };
})(window.Atoll);
