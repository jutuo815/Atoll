/* 通知提示音与微软在线语音播报（Web Audio 柔和提示音 + Microsoft Edge Neural TTS）
 *
 * 默认使用微软在线神经语音（tts_speak 后端命令返回 data:audio/mpeg;base64,...），
 * 离线或网络异常时自动回退系统 speechSynthesis，再回退柔和提示音；
 * 用户可在「设置 → Agent 接入 → 审批与通知」自由切换语音/提示音、音色与语速。
 */
(function (I) {
  const VOICES = [
    { id: "zh-CN-XiaoxiaoNeural", zh: "晓晓（温暖女声）", en: "Xiaoxiao (Chinese Female)" },
    { id: "zh-CN-YunxiNeural", zh: "云希（阳光男声）", en: "Yunxi (Chinese Male)" },
    { id: "zh-CN-XiaoyiNeural", zh: "晓伊（活泼女声）", en: "Xiaoyi (Chinese Female)" },
    { id: "zh-CN-YunjianNeural", zh: "云健（沉稳男声）", en: "Yunjian (Chinese Male)" },
    { id: "zh-CN-YunyangNeural", zh: "云扬（新闻播报）", en: "Yunyang (Chinese News)" },
    { id: "zh-CN-liaoning-XiaobeiNeural", zh: "晓北（东北女声）", en: "Xiaobei (Dongbei Female)" },
    { id: "zh-CN-shaanxi-XiaoniNeural", zh: "晓妮（陕西女声）", en: "Xiaoni (Shaanxi Female)" },
    { id: "en-US-JennyNeural", zh: "Jenny（美式女声）", en: "Jenny (US Female)" },
    { id: "en-US-GuyNeural", zh: "Guy（美式男声）", en: "Guy (US Male)" },
  ];

  let audioCtx = null;
  let currentAudio = null;
  let currentSource = null;
  let playSeq = 0;

  function stopCurrent() {
    if (currentSource) {
      try { currentSource.stop(); } catch (_) {}
      currentSource = null;
    }
    if (currentAudio) {
      try { currentAudio.pause(); } catch (_) {}
      currentAudio = null;
    }
  }

  function decodeBase64ToArrayBuffer(dataUrl) {
    const idx = String(dataUrl).indexOf(",");
    const b64 = idx >= 0 ? String(dataUrl).slice(idx + 1) : String(dataUrl);
    const bin = atob(b64);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    return bytes.buffer;
  }

  async function playDataUrl(dataUrl) {
    stopCurrent();
    // 优先使用 <audio> 播放：在未点击过的 WebView2 窗口中，AudioContext.resume() 可能永久挂起
    if (typeof Audio !== "undefined") {
      try {
        const a = new Audio(String(dataUrl));
        currentAudio = a;
        a.onended = () => { if (currentAudio === a) currentAudio = null; };
        await a.play();
        return true;
      } catch (_) {}
    }
    const AC = window.AudioContext || window.webkitAudioContext;
    if (AC) {
      try {
        if (!audioCtx) audioCtx = new AC();
        if (audioCtx.state === "suspended") {
          await Promise.race([
            audioCtx.resume(),
            new Promise((_, rej) => setTimeout(() => rej(new Error("audioCtx suspended")), 300)),
          ]);
        }
        const buf = await audioCtx.decodeAudioData(decodeBase64ToArrayBuffer(dataUrl));
        const src = audioCtx.createBufferSource();
        src.buffer = buf;
        src.connect(audioCtx.destination);
        currentSource = src;
        src.onended = () => { if (currentSource === src) currentSource = null; };
        src.start(0);
        return true;
      } catch (_) {}
    }
    return false;
  }

  function playChime(kind) {
    try {
      const AC = window.AudioContext || window.webkitAudioContext;
      if (!AC) return;
      if (!audioCtx) audioCtx = new AC();
      if (audioCtx.state === "suspended") audioCtx.resume().catch(() => {});
      const now = audioCtx.currentTime;
      const playTone = (freq, start, dur, gainPeak) => {
        const osc = audioCtx.createOscillator();
        const gain = audioCtx.createGain();
        osc.type = "sine";
        osc.frequency.setValueAtTime(freq, start);
        gain.gain.setValueAtTime(0.0001, start);
        gain.gain.exponentialRampToValueAtTime(gainPeak, start + 0.015);
        gain.gain.exponentialRampToValueAtTime(0.0001, start + dur);
        osc.connect(gain);
        gain.connect(audioCtx.destination);
        osc.start(start);
        osc.stop(start + dur + 0.02);
      };
      if (kind === "wait") {
        playTone(660, now, 0.14, 0.055);
        playTone(880, now + 0.12, 0.18, 0.055);
      } else if (kind === "err" || kind === "error") {
        playTone(330, now, 0.22, 0.06);
      } else {
        playTone(587.3, now, 0.16, 0.045);
      }
    } catch (_) {}
  }

  function speakLocalFallback(text, ratePct, kind) {
    try {
      if (window.speechSynthesis && typeof SpeechSynthesisUtterance !== "undefined") {
        window.speechSynthesis.cancel();
        const u = new SpeechSynthesisUtterance(text);
        u.rate = Math.max(0.5, Math.min(2.0, 1 + (Number(ratePct) || 0) / 100));
        window.speechSynthesis.speak(u);
        return;
      }
    } catch (_) {}
    playChime(kind);
  }

  function buildText(kind, appName, customText, voice) {
    if (customText) return String(customText);
    const name = String(appName || "Agent").trim();
    const isEnVoice = String(voice || "").startsWith("en-");
    if (isEnVoice) {
      if (kind === "wait") return `${name} needs your approval`;
      if (kind === "err" || kind === "error") return `${name} encountered an error`;
      if (kind === "low_quota") return `${name} quota is running low`;
      return `${name} has finished`;
    }
    if (kind === "wait") return `${name} 等待你的审批`;
    if (kind === "err" || kind === "error") return `${name} 执行出错`;
    if (kind === "low_quota") return `${name} 额度即将用完`;
    return `${name} 任务已完成`;
  }

  async function speakOnline(text, voice, rate, kind) {
    const seq = ++playSeq;
    try {
      const dataUrl = await I.invoke("tts_speak", {
        text,
        voice: voice || "zh-CN-XiaoxiaoNeural",
        rate: Number(rate) || 0,
      });
      if (seq !== playSeq) return true;
      if (!dataUrl) {
        speakLocalFallback(text, rate, kind);
        return false;
      }
      const ok = await playDataUrl(dataUrl);
      if (!ok) {
        speakLocalFallback(text, rate, kind);
        return false;
      }
      return true;
    } catch (e) {
      if (seq === playSeq) {
        I.log && I.log(`微软在线语音回退：${e && e.message ? e.message : e}`);
        speakLocalFallback(text, rate, kind);
      }
      return false;
    }
  }

  function play(kind, appName, customText) {
    const a = (I.cfg && I.cfg.get && I.cfg.get().agents) || {};
    const mode = a.sound_mode || "chime";
    if (mode === "chime") {
      playChime(kind);
      return Promise.resolve(true);
    }
    const voice = a.tts_voice || "zh-CN-XiaoxiaoNeural";
    const rate = Number(a.tts_rate) || 0;
    const text = buildText(kind, appName, customText, voice);
    return speakOnline(text, voice, rate, kind);
  }

  /** 用户主动点击「朗读 / 语音简报」：仅在已开启在线语音时走 Edge TTS，默认 chime 模式下走本机离线朗读 */
  function speakText(text) {
    const clean = String(text || "").trim();
    if (!clean) return Promise.resolve(false);
    const a = (I.cfg && I.cfg.get && I.cfg.get().agents) || {};
    const voice = a.tts_voice || "zh-CN-XiaoxiaoNeural";
    const rate = Number(a.tts_rate) || 0;
    if (a.sound_mode === "tts") {
      return speakOnline(clean, voice, rate, "done");
    }
    speakLocalFallback(clean, rate, "done");
    return Promise.resolve(true);
  }

  function preview(voice, rate) {
    const v = voice || "zh-CN-XiaoxiaoNeural";
    const text = String(v).startsWith("en-")
      ? "Hello, DeepSeek has finished your task."
      : "你好，DeepSeek 任务已完成，请查看结果。";
    return speakOnline(text, v, Number(rate) || 0, "done");
  }

  I.notifySound = { VOICES, play, speakText, preview, playChime };
})(window.Atoll);
