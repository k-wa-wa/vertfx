// PWA / モバイルブラウザ向けの操作ガード（ピンチ抑止・文書スクロールロック・キーボード追従）。

let installed = false;

/** 要素またはその祖先に touch-action: none が指定されているか調べる。 */
function hasTouchActionNone(el: Element): boolean {
  let cur: Element | null = el;
  while (cur && cur !== document.documentElement) {
    if (getComputedStyle(cur).touchAction === "none") return true;
    cur = cur.parentElement;
  }
  return false;
}

/** 指の移動方向（dx, dy）にスクロールできる祖先要素があるか調べる。 */
function canScrollInDirection(el: Element, dx: number, dy: number): boolean {
  const vertical = Math.abs(dy) >= Math.abs(dx);
  let cur: Element | null = el;
  while (cur && cur !== document.body && cur !== document.documentElement) {
    const style = getComputedStyle(cur);
    if (vertical) {
      const oy = style.overflowY;
      if ((oy === "auto" || oy === "scroll") && cur.scrollHeight > cur.clientHeight + 1) {
        if (dy > 0 && cur.scrollTop > 0) return true;
        if (dy < 0 && cur.scrollTop + cur.clientHeight < cur.scrollHeight - 1) return true;
      }
    } else {
      const ox = style.overflowX;
      if ((ox === "auto" || ox === "scroll") && cur.scrollWidth > cur.clientWidth + 1) {
        if (dx > 0 && cur.scrollLeft > 0) return true;
        if (dx < 0 && cur.scrollLeft + cur.clientWidth < cur.scrollWidth - 1) return true;
      }
    }
    cur = cur.parentElement;
  }
  return false;
}

/** iOS Safari 等でのピンチズーム・文書スクロール・キーボードずれを防ぐガードを一度だけ組み込む。 */
export function installPwaGuards(): void {
  if (installed) return;
  installed = true;

  // Safari のページピンチ拡大を抑止する
  const preventGesture = (e: Event) => {
    if (e.cancelable) e.preventDefault();
  };
  document.addEventListener("gesturestart", preventGesture, { passive: false });
  document.addEventListener("gesturechange", preventGesture, { passive: false });

  // 2 本指以上のピンチは React Flow のキャンバス内だけ許可し、それ以外は止める（マルチタッチ開始時のみ張る）
  let multiTouchActive = false;
  const onMultiTouchMove = (e: TouchEvent) => {
    if (e.touches.length < 2) return;
    const target = e.target instanceof Element ? e.target : null;
    if (target?.closest(".react-flow")) return;
    if (e.cancelable) e.preventDefault();
  };

  // 1 本指の文書スクロールロック
  let trackingSingleTouch = false;
  let lastX = 0;
  let lastY = 0;

  document.addEventListener(
    "touchstart",
    (e: TouchEvent) => {
      if (e.touches.length >= 2) {
        trackingSingleTouch = false;
        if (!multiTouchActive) {
          multiTouchActive = true;
          document.addEventListener("touchmove", onMultiTouchMove, { passive: false });
        }
      } else if (e.touches.length === 1) {
        trackingSingleTouch = true;
        lastX = e.touches[0].clientX;
        lastY = e.touches[0].clientY;
      }
    },
    { passive: true },
  );

  document.addEventListener(
    "touchmove",
    (e: TouchEvent) => {
      if (!trackingSingleTouch || e.touches.length !== 1) return;
      const touch = e.touches[0];
      const dx = touch.clientX - lastX;
      const dy = touch.clientY - lastY;
      lastX = touch.clientX;
      lastY = touch.clientY;
      if (dx === 0 && dy === 0) return;

      const target = e.target instanceof Element ? e.target : null;
      if (!target) return;

      // 入力欄・React Flow・自前ドラッグ要素（ノブ等）の操作は妨げない
      if (target.closest("input, textarea, select, [contenteditable], .react-flow")) return;
      if (hasTouchActionNone(target)) return;

      if (!canScrollInDirection(target, dx, dy)) {
        if (e.cancelable) e.preventDefault();
      }
    },
    { passive: false },
  );

  const onTouchEndOrCancel = (e: TouchEvent) => {
    if (e.touches.length < 2 && multiTouchActive) {
      multiTouchActive = false;
      document.removeEventListener("touchmove", onMultiTouchMove);
    }
    if (e.touches.length === 1) {
      trackingSingleTouch = true;
      lastX = e.touches[0].clientX;
      lastY = e.touches[0].clientY;
    } else if (e.touches.length === 0) {
      trackingSingleTouch = false;
    }
  };
  document.addEventListener("touchend", onTouchEndOrCancel, { passive: true });
  document.addEventListener("touchcancel", onTouchEndOrCancel, { passive: true });

  // キーボード表示中だけ visualViewport に追従し、閉じたら変数を外して位置を戻す
  const vv = window.visualViewport;
  if (vv) {
    const rootStyle = document.documentElement.style;
    let keyboardOpen = false;

    const updateViewport = () => {
      const heightDiff = window.innerHeight - vv.height;
      if (heightDiff > 100) {
        keyboardOpen = true;
        document.documentElement.dataset.keyboardOpen = "true";
        rootStyle.setProperty("--app-height", `${Math.round(vv.height)}px`);
        rootStyle.setProperty("--app-offset-top", `${Math.round(vv.offsetTop)}px`);
      } else if (keyboardOpen) {
        keyboardOpen = false;
        delete document.documentElement.dataset.keyboardOpen;
        rootStyle.removeProperty("--app-height");
        rootStyle.removeProperty("--app-offset-top");
        window.scrollTo(0, 0);
      }
    };

    vv.addEventListener("resize", updateViewport);
    vv.addEventListener("scroll", updateViewport);
    window.addEventListener("resize", updateViewport);
  }
}
