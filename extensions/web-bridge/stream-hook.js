// Atoll Web Bridge · 通用流式响应探针（MAIN world, document_start）
//
// 职责：拦截页面的 fetch / EventSource 流式对话生命周期（开流 / 结束 / 出错），
// 经 CustomEvent('atoll-stream-state') 通知隔离世界的 content.js。
//
// 隐私红线：绝不读取、不解码、不缓存任何请求或响应正文，只观察流是否打开与关闭。

(() => {
  'use strict';
  if (window.__atollStreamHookInstalled) return;
  window.__atollStreamHookInstalled = true;

  let activeStreams = 0;

  function notify(err) {
    try {
      window.dispatchEvent(
        new CustomEvent('atoll-stream-state', {
          detail: { active: activeStreams > 0, err: !!err },
        }),
      );
    } catch (_) {}
  }

  function inc() {
    activeStreams += 1;
    if (activeStreams === 1) notify(false);
  }

  function dec(err) {
    activeStreams = Math.max(0, activeStreams - 1);
    if (activeStreams === 0 || err) notify(!!err);
  }

  function isStreamContentType(ct) {
    const s = String(ct || '').toLowerCase();
    return (
      s.includes('text/event-stream') ||
      s.includes('application/x-ndjson') ||
      s.includes('application/jsonl') ||
      s.includes('application/stream+json') ||
      s.includes('multipart/mixed')
    );
  }

  function reqMethod(input, init) {
    if (init && init.method) return String(init.method).toUpperCase();
    if (input && typeof input === 'object' && input.method) {
      return String(input.method).toUpperCase();
    }
    return 'GET';
  }

  // 1. 包装 window.fetch：对流式响应通过零拷贝透传 TransformStream 追踪结束时刻
  const origFetch = window.fetch;
  if (typeof origFetch === 'function' && typeof TransformStream === 'function') {
    window.fetch = function atollFetch(input, init) {
      const method = reqMethod(input, init);
      return origFetch.apply(this, arguments).then((res) => {
        try {
          if (!res || !res.body) return res;
          const ct = res.headers ? res.headers.get('content-type') : '';
          // 只追踪显式 SSE / NDJSON 流式响应，避免普通后台上报 POST 响应体未被消费导致永不结束
          if (!isStreamContentType(ct)) return res;

          let closed = false;
          let safetyTimer = null;
          const finish = (err) => {
            if (closed) return;
            closed = true;
            if (safetyTimer) {
              clearTimeout(safetyTimer);
              safetyTimer = null;
            }
            dec(err);
          };

          inc();
          // 兜底：若 180 秒无新数据块（或调用方未消费 body），自动释放，防止常驻流锁死忙碌态
          const bumpSafety = () => {
            if (safetyTimer) clearTimeout(safetyTimer);
            safetyTimer = setTimeout(() => finish(false), 180_000);
          };
          bumpSafety();
          const ts = new TransformStream({
            transform(chunk, controller) {
              bumpSafety();
              controller.enqueue(chunk);
            },
            flush() {
              finish(false);
            },
          });
          const piped = res.body.pipeThrough(ts);
          // 捕获取消 / 异常断流
          const origCancel = piped.cancel.bind(piped);
          piped.cancel = function (...args) {
            finish(false);
            return origCancel(...args);
          };
          Object.defineProperty(res, 'body', {
            value: piped,
            configurable: true,
          });
        } catch (_) {}
        return res;
      });
    };
  }

  // 2. 包装 window.EventSource
  const OrigES = window.EventSource;
  if (typeof OrigES === 'function') {
    window.EventSource = function AtollEventSource(url, cfg) {
      const es = new OrigES(url, cfg);
      let closed = false;
      const done = (err) => {
        if (closed) return;
        closed = true;
        dec(err);
      };
      inc();
      es.addEventListener('error', () => {
        if (es.readyState === OrigES.CLOSED) done(true);
      });
      const origClose = es.close.bind(es);
      es.close = function () {
        done(false);
        return origClose();
      };
      return es;
    };
    window.EventSource.prototype = OrigES.prototype;
    window.EventSource.CONNECTING = OrigES.CONNECTING;
    window.EventSource.OPEN = OrigES.OPEN;
    window.EventSource.CLOSED = OrigES.CLOSED;
  }
})();
