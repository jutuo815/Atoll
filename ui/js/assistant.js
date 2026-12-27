/* 今日助手独立小窗逻辑（对话 / 待办 / 长期记忆 + 微软在线语音朗读） */
(function (I) {
  const esc = I.esc;
  const $ = (id) => document.getElementById(id);
  let state = { todos: [], memories: [], messages: [], api_ready: false };
  let busy = false;
  let moodTimer = null;

  const MOOD_IMG = {
    idle: "assets/atoll/idle.png",
    think: "assets/atoll/think.png",
    speak: "assets/atoll/think.png",
    happy: "assets/atoll/happy.png",
    sleep: "assets/atoll/sleep.png",
  };

  function setMood(mood, autoResetMs) {
    const el = $("astMascot");
    const img = $("astMascotImg");
    const m = mood || "idle";
    if (el) {
      el.classList.remove("idle", "think", "speak", "happy", "sleep");
      el.classList.add(m);
    }
    if (img) img.setAttribute("src", MOOD_IMG[m] || MOOD_IMG.idle);
    if (moodTimer) clearTimeout(moodTimer);
    if (autoResetMs) {
      moodTimer = setTimeout(() => setMood("idle"), autoResetMs);
    }
  }

  function switchTab(name) {
    document.querySelectorAll(".ast-tab").forEach((b) => {
      b.classList.toggle("on", b.dataset.tab === name);
    });
    $("paneChat").hidden = name !== "chat";
    $("paneTodos").hidden = name !== "todos";
    $("paneMemory").hidden = name !== "memory";
    if (name === "chat") $("astInput").focus();
    if (name === "todos") $("astTodoIn").focus();
    if (name === "memory") $("astMemIn").focus();
  }

  function tr(k, fb) {
    return I.t && I.t(k) !== k ? I.t(k) : fb;
  }

  function renderMessages() {
    const box = $("astMsgs");
    const list = state.messages || [];
    if (!list.length) {
      box.innerHTML = `<div class="ast-empty">${esc(tr("ast.chat.empty", "可直接说“10分钟后提醒我喝水”、“记住 …”或点上方快捷指令"))}</div>`;
      return;
    }
    box.innerHTML = list
      .map((m, idx) => {
        const isAst = m.role === "assistant";
        const foot = isAst
          ? `<div class="ast-msg-foot"><button class="ast-speak" data-speak="${idx}">${esc(tr("ast.speak", "朗读"))}</button></div>`
          : "";
        return `<div class="ast-msg ${isAst ? "assistant" : "user"}">${esc(m.content || "")}${foot}</div>`;
      })
      .join("");
    box.scrollTop = box.scrollHeight;
  }

  function renderTodos() {
    const box = $("astTodoList");
    const list = state.todos || [];
    if (!list.length) {
      box.innerHTML = `<div class="ast-empty">${esc(tr("ast.todos.empty", "今日暂无待办"))}</div>`;
      return;
    }
    box.innerHTML = list
      .map(
        (t) => `<div class="ast-item${t.done ? " done" : ""}">
          <button class="ast-it-btn" data-toggle="${esc(String(t.id))}">${t.done ? "✓" : "○"}</button>
          <span class="ast-it-txt">${esc(t.title || "")}</span>
          ${t.due_label ? `<span class="ast-it-due">${esc(t.due_label)}</span>` : ""}
          <button class="ast-it-btn" data-del-todo="${esc(String(t.id))}">✕</button>
        </div>`
      )
      .join("");
  }

  function renderMemories() {
    const box = $("astMemList");
    const list = state.memories || [];
    if (!list.length) {
      box.innerHTML = `<div class="ast-empty">${esc(tr("ast.mem.empty", "暂无长期记忆"))}</div>`;
      return;
    }
    box.innerHTML = list
      .map(
        (m) => `<div class="ast-item">
          <span class="ast-it-txt">${esc(m.content || "")}</span>
          <button class="ast-it-btn" data-del-mem="${esc(String(m.id))}">✕</button>
        </div>`
      )
      .join("");
  }

  function renderAll() {
    renderMessages();
    renderTodos();
    renderMemories();
  }

  async function refresh() {
    try {
      state = (await I.invoke("assistant_state")) || state;
      renderAll();
    } catch (_) {}
  }

  async function sendChat(text, forceClip) {
    const msg = String(text || "").trim();
    if (!msg || busy) return;
    busy = true;
    setMood("think");
    $("astSend").disabled = true;
    const useClip = forceClip || $("astUseClip").checked;
    state.messages = [...(state.messages || []), { role: "user", content: msg }];
    renderMessages();
    try {
      const res = await I.invoke("assistant_chat", { text: msg, includeClipboard: !!useClip });
      if (res && res.state) state = res.state;
      renderAll();
      setMood("happy", 1400);
    } catch (e) {
      state.messages = [
        ...(state.messages || []),
        { role: "assistant", content: `出错：${e && e.message ? e.message : e}` },
      ];
      renderMessages();
      setMood("idle");
    } finally {
      busy = false;
      $("astSend").disabled = false;
      $("astUseClip").checked = false;
      $("astInput").focus();
    }
  }

  async function applySeed(seed) {
    if (!seed) return;
    switchTab("chat");
    if (seed === "__CLIP__") {
      $("astUseClip").checked = true;
      await sendChat("请帮我总结并提炼剪贴板里的关键信息", true);
    } else {
      $("astInput").value = seed;
      $("astInput").focus();
    }
  }

  document.querySelectorAll(".ast-tab").forEach((b) => {
    b.addEventListener("click", () => switchTab(b.dataset.tab));
  });

  $("astClose").addEventListener("click", () => I.invoke("assistant_close").catch(() => {}));
  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape") I.invoke("assistant_close").catch(() => {});
  });

  $("astChatForm").addEventListener("submit", (e) => {
    e.preventDefault();
    const v = $("astInput").value;
    $("astInput").value = "";
    void sendChat(v, false);
  });

  $("astTodoForm").addEventListener("submit", async (e) => {
    e.preventDefault();
    const v = $("astTodoIn").value.trim();
    if (!v) return;
    $("astTodoIn").value = "";
    await I.invoke("assistant_add_todo", { title: v, dueAt: null }).catch(() => {});
    await refresh();
  });

  $("astMemForm").addEventListener("submit", async (e) => {
    e.preventDefault();
    const v = $("astMemIn").value.trim();
    if (!v) return;
    $("astMemIn").value = "";
    await I.invoke("assistant_add_memory", { content: v, category: "preference" }).catch(() => {});
    await refresh();
  });

  document.querySelectorAll("[data-quick]").forEach((b) => {
    b.addEventListener("click", () => {
      const q = b.dataset.quick;
      if (q === "总结剪贴板") {
        void sendChat("请帮我总结剪贴板内容", true);
      } else {
        void sendChat(q, false);
      }
    });
  });

  $("astClearChat").addEventListener("click", async () => {
    await I.invoke("assistant_clear_messages").catch(() => {});
    await refresh();
  });

  $("astMsgs").addEventListener("click", (e) => {
    const btn = e.target.closest("[data-speak]");
    if (!btn) return;
    const m = (state.messages || [])[Number(btn.dataset.speak)];
    if (m && m.content && I.notifySound) {
      setMood("speak", 4000);
      if (I.notifySound.speakText) void I.notifySound.speakText(m.content);
      else if (I.notifySound.play) void I.notifySound.play("done", "", m.content);
    }
  });

  $("astTodoList").addEventListener("click", async (e) => {
    const tog = e.target.closest("[data-toggle]");
    if (tog) {
      await I.invoke("assistant_toggle_todo", { id: Number(tog.dataset.toggle) }).catch(() => {});
      setMood("happy", 1400);
      return refresh();
    }
    const del = e.target.closest("[data-del-todo]");
    if (del) {
      await I.invoke("assistant_delete_todo", { id: Number(del.dataset.delTodo) }).catch(() => {});
      return refresh();
    }
  });

  $("astMemList").addEventListener("click", async (e) => {
    const del = e.target.closest("[data-del-mem]");
    if (del) {
      await I.invoke("assistant_delete_memory", { id: Number(del.dataset.delMem) }).catch(() => {});
      return refresh();
    }
  });

  (async function boot() {
    if (window.AtollWinSync) await window.AtollWinSync.boot();
    if (I.cfg && I.cfg.load) await I.cfg.load();
    await refresh();
    try {
      const seed = await I.invoke("assistant_seed");
      if (seed) await applySeed(seed);
    } catch (_) {}
    if (I.listen) {
      I.listen("atoll://assistant-open", (ev) => {
        void refresh();
        if (ev && ev.payload) void applySeed(String(ev.payload));
      });
    }
    $("astInput").focus();
  })();
})(window.Atoll);
