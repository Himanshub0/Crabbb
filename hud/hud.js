(() => {
  const hud = document.getElementById("hud");
  const transcriptEl = document.getElementById("transcript");
  const badgeEl = document.getElementById("badge");
  const canvas = document.getElementById("led-matrix");
  const ctx = canvas.getContext("2d");

  const COLS = 7;
  const ROWS = 4;
  const DOT_SIZE = 3.2;
  const GAP_X = 8;
  const GAP_Y = 5.5;
  const OFFSET_X = 4;
  const OFFSET_Y = 2.75;

  let currentState = "idle";
  let levels = new Array(COLS).fill(0.08);
  let targetRms = 0;
  let rafId = null;
  let timerInterval = null;
  let startedAt = 0;
  let autoHideTimeout = null;
  let scanPhase = 0;

  function formatElapsed(ms) {
    const totalSec = Math.floor(ms / 1000);
    const mm = String(Math.floor(totalSec / 60)).padStart(2, "0");
    const ss = String(totalSec % 60).padStart(2, "0");
    return `${mm}:${ss}`;
  }

  function clearTimers() {
    if (timerInterval) {
      clearInterval(timerInterval);
      timerInterval = null;
    }
    if (autoHideTimeout) {
      clearTimeout(autoHideTimeout);
      autoHideTimeout = null;
    }
  }

  function startAnimation() {
    if (rafId !== null) return;
    const tick = () => {
      renderMatrix();
      if (currentState !== "idle") {
        rafId = requestAnimationFrame(tick);
      } else {
        rafId = null;
      }
    };
    rafId = requestAnimationFrame(tick);
  }

  function renderMatrix() {
    ctx.clearRect(0, 0, canvas.width, canvas.height);

    if (currentState === "listening") {
      // Shift wave gently and inject latest RMS at center/edges
      for (let i = 0; i < COLS; i++) {
        const wave = 0.65 + 0.35 * Math.sin(Date.now() * 0.01 + i * 0.9);
        const goal = Math.min(1, Math.max(0.08, targetRms * wave * 1.4));
        levels[i] += (goal - levels[i]) * 0.28;
      }
    } else if (currentState === "transcribing") {
      scanPhase += 0.14;
    }

    for (let c = 0; c < COLS; c++) {
      for (let r = 0; r < ROWS; r++) {
        const x = OFFSET_X + c * GAP_X;
        const y = OFFSET_Y + (ROWS - 1 - r) * GAP_Y;
        const threshold = (r + 1) / ROWS;

        let color = "rgba(255, 255, 255, 0.08)";

        if (currentState === "listening") {
          if (levels[c] >= threshold - 0.12) {
            color = "#FF4D00";
          }
        } else if (currentState === "transcribing") {
          const dist = Math.abs((scanPhase % (COLS + 2)) - 1 - c);
          if (dist < 1.35) {
            color = "#F59E0B";
          }
        } else if (currentState === "done") {
          color = "#10B981";
        } else if (currentState === "error") {
          color = r % 2 === 0 ? "#EF4444" : "rgba(239, 68, 68, 0.28)";
        }

        ctx.fillStyle = color;
        ctx.beginPath();
        ctx.arc(x, y, DOT_SIZE / 2, 0, Math.PI * 2);
        ctx.fill();
      }
    }
  }

  function setState(state, payload = {}) {
    clearTimers();
    currentState = state;
    hud.className = `hud state-${state}`;

    if (state === "idle") {
      hud.classList.remove("visible");
      targetRms = 0;
      levels.fill(0.08);
      return;
    }

    // Force reflow so transition snaps cleanly from idle
    requestAnimationFrame(() => hud.classList.add("visible"));

    if (state === "listening") {
      startedAt = Date.now();
      transcriptEl.textContent = payload.text || "Listening...";
      badgeEl.textContent = "REC 00:00";
      timerInterval = setInterval(() => {
        badgeEl.textContent = `REC ${formatElapsed(Date.now() - startedAt)}`;
      }, 250);
    } else if (state === "transcribing") {
      transcriptEl.textContent = payload.text || "Transcribing...";
      badgeEl.textContent = "PROCESSING";
    } else if (state === "done") {
      const latency = payload.latency_ms ?? payload.latencyMs;
      transcriptEl.textContent = payload.text || "Pasted";
      badgeEl.textContent =
        typeof latency === "number" ? `${latency}ms · LOCAL` : "DONE · LOCAL";
      autoHideTimeout = setTimeout(() => setState("idle"), 350);
    } else if (state === "error") {
      transcriptEl.textContent = payload.reason || "NO MIC INPUT";
      badgeEl.textContent = "ERROR";
      autoHideTimeout = setTimeout(() => setState("idle"), 1800);
    }

    startAnimation();
  }

  function setRms(rms) {
    targetRms = Math.min(1, Math.max(0, Number(rms) || 0));
  }

  function setPartial(text) {
    if (currentState === "listening" && text) {
      transcriptEl.textContent = text;
    }
  }

  // Expose API for debugging/browser preview
  window.crabbHud = { setState, setRms, setPartial };

  // Wire Tauri v2 event listeners when running inside WebView2
  const listen = window.__TAURI__?.event?.listen;
  if (typeof listen === "function") {
    listen("hud:state", (e) => {
      const p = e.payload || {};
      setState(p.state || "idle", p);
    });
    listen("hud:rms", (e) => {
      setRms(typeof e.payload === "number" ? e.payload : e.payload?.rms);
    });
    listen("hud:partial", (e) => {
      setPartial(typeof e.payload === "string" ? e.payload : e.payload?.text);
    });
  }
})();
