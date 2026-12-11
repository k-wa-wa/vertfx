// タップの記録（URL に ?debug を付けたときだけ動く）。
// iOS で「ボタンが凹むのに押したことにならない」原因を調べるため、指が触れてから 0.6 秒の間に届いたイベントと、
// その間に変わった画面の要素をまとめて、サーバーのログへ送る。

type Send = (msg: string) => void;

function describe(t: EventTarget | null): string {
  if (!(t instanceof Element)) return String(t && (t as Node).nodeName);
  const cls = typeof t.className === "string" ? t.className.trim().split(/\s+/).slice(0, 2).join(".") : "";
  const text = (t.textContent ?? "").trim().replace(/\s+/g, " ").slice(0, 14);
  return `${t.tagName.toLowerCase()}${cls ? "." + cls : ""}${text ? `「${text}」` : ""}`;
}

export function installTapDebug(send: Send) {
  if (!/[?&]debug\b/.test(location.search)) return;

  let t0 = 0;
  let lines: string[] = [];
  let mutations = new Map<string, number>();
  let timer: number | null = null;

  const flush = () => {
    const muts = [...mutations.entries()].map(([k, n]) => `${k}×${n}`).join(", ");
    send(`${lines.join(" | ")} || 変化: ${muts || "なし"}`);
    lines = [];
    mutations = new Map();
    timer = null;
  };

  const record = (e: Event, phase: string) => {
    const dt = Math.round(performance.now() - t0);
    const extra = e.defaultPrevented ? " 既定動作を止められた" : "";
    lines.push(`${dt}ms ${e.type}${phase}${extra} ${describe(e.target)}`);
  };

  // 捕捉段階で、届いたことを記録する
  for (const type of ["touchstart", "touchend", "touchcancel", "pointerdown", "pointerup", "pointercancel", "mouseover", "mousedown", "mouseup", "click"]) {
    document.addEventListener(
      type,
      (e) => {
        if (type === "touchstart") {
          if (timer !== null) flush();
          t0 = performance.now();
          timer = window.setTimeout(flush, 600);
        }
        if (timer !== null) record(e, "");
      },
      { capture: true, passive: true },
    );
  }
  // 泡の段階の最後で、誰かに止められたかを記録する
  for (const type of ["touchend", "click"]) {
    window.addEventListener(type, (e) => {
      if (timer !== null && e.defaultPrevented) record(e, "(後)");
    });
  }

  // 指が触れてからの、画面の変化（要素の出し入れ・属性・文字）
  new MutationObserver((list) => {
    if (timer === null) return;
    for (const m of list) {
      let key: string;
      if (m.type === "childList") {
        const added = [...m.addedNodes].filter((n) => n instanceof Element).map(describe);
        const removed = [...m.removedNodes].filter((n) => n instanceof Element).map(describe);
        if (added.length === 0 && removed.length === 0) key = `文字 ${describe(m.target)}`;
        else key = `${added.length ? "+" + added.join("+") : ""}${removed.length ? "-" + removed.join("-") : ""} @${describe(m.target)}`;
      } else if (m.type === "attributes") {
        key = `${m.attributeName} ${describe(m.target)}`;
      } else {
        key = `文字 ${describe(m.target.parentElement)}`;
      }
      key = key.slice(0, 90);
      mutations.set(key, (mutations.get(key) ?? 0) + 1);
    }
  }).observe(document.body, { subtree: true, childList: true, attributes: true, characterData: true });

  const badge = document.createElement("div");
  badge.textContent = "タップ記録中";
  badge.style.cssText = "position:fixed;left:50%;top:4px;transform:translateX(-50%);z-index:9999;font-size:11px;padding:2px 8px;border-radius:6px;background:#ff9f0a;color:#000;pointer-events:none";
  document.body.appendChild(badge);
}
