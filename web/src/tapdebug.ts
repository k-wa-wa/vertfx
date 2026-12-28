// タップの記録（開発者設定の「計測表示」または URL の ?debug が有効なときに動く）。
// iOS で「ボタンが凹むのに押したことにならない」原因を調べるため、指が触れてから 0.6 秒の間に届いたイベントと、
// その間に変わった画面の要素をまとめて、サーバーのログへ送る。

type Send = (msg: string) => void;

const CAPTURE_EVENTS = [
  "touchstart",
  "touchend",
  "touchcancel",
  "pointerdown",
  "pointerup",
  "pointercancel",
  "mouseover",
  "mousedown",
  "mouseup",
  "click",
] as const;

const BUBBLE_EVENTS = ["touchend", "click"] as const;

function describe(t: EventTarget | null): string {
  if (!(t instanceof Element)) return String(t && (t as Node).nodeName);
  const cls =
    typeof t.className === "string"
      ? t.className.trim().split(/\s+/).slice(0, 2).join(".")
      : "";
  const text = (t.textContent ?? "").trim().replace(/\s+/g, " ").slice(0, 14);
  return `${t.tagName.toLowerCase()}${cls ? "." + cls : ""}${text ? `「${text}」` : ""}`;
}

export function hasDebugQueryParam(): boolean {
  return /[?&]debug\b/.test(location.search);
}

export interface TapDebugController {
  setEnabled: (enabled: boolean) => void;
  destroy: () => void;
}

export function createTapDebug(send: Send): TapDebugController {
  let active = false;
  let t0 = 0;
  let lines: string[] = [];
  let mutations = new Map<string, number>();
  let timer: number | null = null;
  let observer: MutationObserver | null = null;
  let badge: HTMLDivElement | null = null;

  const stopObserver = () => {
    observer?.disconnect();
  };

  const startObserver = () => {
    if (!observer) return;
    observer.observe(document.body, {
      subtree: true,
      childList: true,
      attributes: true,
      characterData: true,
    });
  };

  const flush = () => {
    const muts = [...mutations.entries()].map(([k, n]) => `${k}×${n}`).join(", ");
    send(`${lines.join(" | ")} || 変化: ${muts || "なし"}`);
    lines = [];
    mutations = new Map();
    timer = null;
    stopObserver();
  };

  const record = (e: Event, phase: string) => {
    const dt = Math.round(performance.now() - t0);
    const extra = e.defaultPrevented ? " 既定動作を止められた" : "";
    lines.push(`${dt}ms ${e.type}${phase}${extra} ${describe(e.target)}`);
  };

  const captureHandlers = CAPTURE_EVENTS.map((type) => {
    const fn = (e: Event) => {
      if (type === "touchstart") {
        if (timer !== null) flush();
        t0 = performance.now();
        // 触れている間だけ DOM 変化を監視し、待機中は 10Hz 更新で発火させない
        startObserver();
        timer = window.setTimeout(flush, 600);
      }
      if (timer !== null) record(e, "");
    };
    return [type, fn] as const;
  });

  const bubbleHandlers = BUBBLE_EVENTS.map((type) => {
    const fn = (e: Event) => {
      if (timer !== null && e.defaultPrevented) record(e, "(後)");
    };
    return [type, fn] as const;
  });

  const enable = () => {
    if (active) return;
    active = true;
    for (const [type, fn] of captureHandlers) {
      document.addEventListener(type, fn, { capture: true, passive: true });
    }
    for (const [type, fn] of bubbleHandlers) {
      window.addEventListener(type, fn);
    }
    observer = new MutationObserver((list) => {
      if (timer === null) return;
      for (const m of list) {
        let key: string;
        if (m.type === "childList") {
          const added = [...m.addedNodes].filter((n) => n instanceof Element).map(describe);
          const removed = [...m.removedNodes].filter((n) => n instanceof Element).map(describe);
          if (added.length === 0 && removed.length === 0) key = `文字 ${describe(m.target)}`;
          else
            key = `${added.length ? "+" + added.join("+") : ""}${removed.length ? "-" + removed.join("-") : ""} @${describe(m.target)}`;
        } else if (m.type === "attributes") {
          key = `${m.attributeName} ${describe(m.target)}`;
        } else {
          key = `文字 ${describe(m.target.parentElement)}`;
        }
        key = key.slice(0, 90);
        mutations.set(key, (mutations.get(key) ?? 0) + 1);
      }
    });

    badge = document.createElement("div");
    badge.textContent = "タップ記録中";
    badge.style.cssText =
      "position:fixed;left:50%;top:4px;transform:translateX(-50%);z-index:9999;font-size:11px;padding:2px 8px;border-radius:6px;background:#ff9f0a;color:#000;pointer-events:none";
    document.body.appendChild(badge);
  };

  const disable = () => {
    if (!active) return;
    active = false;
    if (timer !== null) {
      clearTimeout(timer);
      timer = null;
    }
    lines = [];
    mutations = new Map();
    for (const [type, fn] of captureHandlers) {
      document.removeEventListener(type, fn, { capture: true });
    }
    for (const [type, fn] of bubbleHandlers) {
      window.removeEventListener(type, fn);
    }
    observer?.disconnect();
    observer = null;
    badge?.remove();
    badge = null;
  };

  return {
    setEnabled(enabled: boolean) {
      if (enabled) enable();
      else disable();
    },
    destroy() {
      disable();
    },
  };
}
