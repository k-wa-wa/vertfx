(function () {
  const data = window.__GALLERY_DATA__;
  const root = document.getElementById("app");
  if (!data || !root) {
    if (root) root.textContent = "ギャラリーデータが見つからない。";
    return;
  }

  const viewports = data.viewports || [];
  let activeViewport = viewports[0] ? viewports[0].name : "";
  let filterText = "";
  let searchOpen = false;
  let modalState = null;
  let flakyOpen = true;
  let unchangedOpen = false;
  const cardViews = new Map();

  function esc(str) {
    return String(str)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function isPortraitViewport(vpName) {
    const vp = viewports.find((v) => v.name === vpName);
    if (!vp) return vpName === "mobile";
    return vp.height > vp.width;
  }

  function storybookHref(storyId, viewportName) {
    const base = data.storybookUrl || "../storybook/";
    const joiner = base.includes("?") ? "&" : "?";
    return (
      base +
      joiner +
      "path=/story/" +
      encodeURIComponent(storyId) +
      "&globals=viewport.value:" +
      encodeURIComponent(viewportName)
    );
  }

  function matchesFilter(item) {
    const q = filterText.trim().toLowerCase();
    if (!q) return true;
    return (
      (item.title || "").toLowerCase().includes(q) ||
      (item.name || "").toLowerCase().includes(q) ||
      (item.storyId || "").toLowerCase().includes(q)
    );
  }

  function formatRatio(ratio) {
    if (typeof ratio !== "number") return "";
    return (ratio * 100).toFixed(3) + "%";
  }

  function formatTimestamp(iso) {
    if (!iso) return "";
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return String(iso);
    try {
      return new Intl.DateTimeFormat("ja-JP", {
        year: "numeric",
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
      }).format(d);
    } catch {
      return String(iso);
    }
  }

  function getCardView(key) {
    return cardViews.get(key) || "side-by-side";
  }

  function buildSliderHtml(baseSrc, headSrc, labelBase, labelHead, initialPct, uid) {
    const pct = typeof initialPct === "number" ? initialPct : 50;
    return (
      '<div class="gal-slider-wrap" data-slider-uid="' + esc(uid) + '">' +
        '<div class="gal-slider-stage">' +
          '<img class="gal-slider-base" src="' + esc(baseSrc) + '" alt="' + esc(labelBase) + '" />' +
          '<div class="gal-slider-head-layer" style="clip-path: inset(0 0 0 ' + pct + '%)">' +
            '<img src="' + esc(headSrc) + '" alt="' + esc(labelHead) + '" />' +
          "</div>" +
          '<div class="gal-slider-divider" style="left: ' + pct + '%"></div>' +
          '<button type="button" class="gal-slider-handle" style="left: ' + pct + '%" aria-label="比較スライダー">↔</button>' +
        "</div>" +
        '<div class="gal-slider-caption">' +
          "<span>Base</span>" +
          '<input class="gal-slider-range" type="range" min="0" max="100" value="' + pct + '" aria-label="比較位置" />' +
          "<span>Head</span>" +
        "</div>" +
      "</div>"
    );
  }

  function wireSliders(container) {
    const wraps = container.querySelectorAll(".gal-slider-wrap");
    wraps.forEach(function (wrap) {
      const stage = wrap.querySelector(".gal-slider-stage");
      const layer = wrap.querySelector(".gal-slider-head-layer");
      const divider = wrap.querySelector(".gal-slider-divider");
      const handle = wrap.querySelector(".gal-slider-handle");
      const range = wrap.querySelector(".gal-slider-range");
      if (!stage || !layer || !divider || !handle || !range) return;

      function setPct(next) {
        const clamped = Math.max(0, Math.min(100, next));
        layer.style.clipPath = "inset(0 0 0 " + clamped + "%)";
        divider.style.left = clamped + "%";
        handle.style.left = clamped + "%";
        range.value = String(Math.round(clamped));
      }

      function pctFromClientX(clientX) {
        const rect = stage.getBoundingClientRect();
        if (rect.width <= 0) return 50;
        return ((clientX - rect.left) / rect.width) * 100;
      }

      let dragging = false;
      handle.addEventListener("pointerdown", function (e) {
        dragging = true;
        handle.setPointerCapture(e.pointerId);
        setPct(pctFromClientX(e.clientX));
      });
      handle.addEventListener("pointermove", function (e) {
        if (!dragging) return;
        setPct(pctFromClientX(e.clientX));
      });
      handle.addEventListener("pointerup", function () {
        dragging = false;
      });
      handle.addEventListener("pointercancel", function () {
        dragging = false;
      });
      stage.addEventListener("click", function (e) {
        if (e.target === handle) return;
        setPct(pctFromClientX(e.clientX));
      });
      range.addEventListener("input", function () {
        setPct(Number(range.value));
      });
    });
  }

  function renderGridThumbItem(item, imgSrc, showGroup) {
    const sbUrl = storybookHref(item.storyId, item.viewport);
    return (
      '<article class="gal-item">' +
        '<button type="button" class="gal-thumb-btn" data-open-entry="' + esc(item.key) + '" aria-label="' + esc(item.name) + ' を拡大">' +
          '<img src="' + esc(imgSrc) + '" alt="' + esc(item.name) + '" loading="lazy" />' +
        "</button>" +
        '<div class="gal-item-caption">' +
          (showGroup && item.title
            ? '<div class="gal-item-group">' + esc(item.title) + "</div>"
            : "") +
          '<div class="gal-item-name">' + esc(item.name) + "</div>" +
          '<a class="gal-sb-link" href="' + esc(sbUrl) + '" target="_blank" rel="noopener noreferrer">Storybook で開く</a>' +
        "</div>" +
      "</article>"
    );
  }

  function renderCompareCard(item, idx) {
    const sbUrl = storybookHref(item.storyId, item.viewport);
    const view = getCardView(item.key);
    const orientClass = isPortraitViewport(item.viewport) ? "is-portrait" : "is-landscape";
    const metaParts = [];
    if (typeof item.diffPixels === "number") {
      metaParts.push("差分 " + item.diffPixels + " px (" + formatRatio(item.diffRatio) + ")");
    }
    if (item.sizeChanged) {
      metaParts.push("サイズ変化あり");
    }
    if (item.head) {
      metaParts.push("Head " + item.head.width + "×" + item.head.height);
    }
    if (item.base) {
      metaParts.push("Base " + item.base.width + "×" + item.base.height);
    }

    let bodyHtml = "";
    if (view === "slider") {
      bodyHtml = buildSliderHtml(
        item.base.src,
        item.head.src,
        item.name + " Base",
        item.name + " Head",
        50,
        "card-" + idx,
      );
    } else {
      bodyHtml =
        '<div class="gal-side-by-side ' + orientClass + '">' +
          '<div class="gal-pane">' +
            '<div class="gal-pane-label"><span>Base</span><span>' + item.base.width + "×" + item.base.height + "</span></div>" +
            '<button type="button" class="gal-pane-img-btn" data-open-entry="' + esc(item.key) + '">' +
              '<img src="' + esc(item.base.src) + '" alt="' + esc(item.name) + ' Base" loading="lazy" />' +
            "</button>" +
          "</div>" +
          '<div class="gal-pane">' +
            '<div class="gal-pane-label"><span>Diff</span><span>' + esc(item.diffPixels + " px") + "</span></div>" +
            '<button type="button" class="gal-pane-img-btn" data-open-entry="' + esc(item.key) + '">' +
              '<img src="' + esc(item.diff.src) + '" alt="' + esc(item.name) + ' Diff" loading="lazy" />' +
            "</button>" +
          "</div>" +
          '<div class="gal-pane">' +
            '<div class="gal-pane-label"><span>Head</span><span>' + item.head.width + "×" + item.head.height + "</span></div>" +
            '<button type="button" class="gal-pane-img-btn" data-open-entry="' + esc(item.key) + '">' +
              '<img src="' + esc(item.head.src) + '" alt="' + esc(item.name) + ' Head" loading="lazy" />' +
            "</button>" +
          "</div>" +
        "</div>";
    }

    return (
      '<article class="gal-compare-item">' +
        '<div class="gal-compare-head">' +
          '<div class="gal-compare-title-wrap">' +
            '<div class="gal-compare-group">' + esc(item.title) + "</div>" +
            '<div class="gal-compare-name">' + esc(item.name) + "</div>" +
          "</div>" +
          '<div class="gal-compare-actions">' +
            '<div class="gal-seg" role="group" aria-label="比較表示切替">' +
              '<button type="button" class="gal-seg-btn ' + (view === "side-by-side" ? "is-active" : "") + '" data-card-view-key="' + esc(item.key) + '" data-card-view="side-by-side">並べて</button>' +
              '<button type="button" class="gal-seg-btn ' + (view === "slider" ? "is-active" : "") + '" data-card-view-key="' + esc(item.key) + '" data-card-view="slider">スライド</button>' +
            "</div>" +
            '<a class="gal-sb-link" href="' + esc(sbUrl) + '" target="_blank" rel="noopener noreferrer">Storybook で開く</a>' +
          "</div>" +
        "</div>" +
        bodyHtml +
        '<div class="gal-compare-foot">' + esc(metaParts.join(" · ")) + "</div>" +
      "</article>"
    );
  }

  function renderSingleMode() {
    const items = (data.entries || []).filter(function (item) {
      return item.viewport === activeViewport && matchesFilter(item);
    });
    if (items.length === 0) {
      return '<div class="gal-empty">表示できる画面が無い。</div>';
    }

    const orientClass = isPortraitViewport(activeViewport) ? "is-portrait" : "is-landscape";
    const groups = new Map();
    for (const item of items) {
      const groupName = item.title || "その他";
      if (!groups.has(groupName)) groups.set(groupName, []);
      groups.get(groupName).push(item);
    }

    let html = "";
    groups.forEach(function (groupItems, groupTitle) {
      html +=
        '<section class="gal-section">' +
          '<div class="gal-section-head">' +
            '<h2 class="gal-section-title">' + esc(groupTitle) + '<span class="gal-section-count">' + groupItems.length + "</span></h2>" +
          "</div>" +
          '<div class="gal-grid ' + orientClass + '">' +
            groupItems
              .map(function (item) {
                return renderGridThumbItem(item, item.src, false);
              })
              .join("") +
          "</div>" +
        "</section>";
    });
    return html;
  }

  function renderCompareMode() {
    const vpItems = (data.entries || []).filter(function (item) {
      return item.viewport === activeViewport && matchesFilter(item);
    });
    const changed = vpItems.filter((i) => i.status === "changed");
    const added = vpItems.filter((i) => i.status === "added");
    const removed = vpItems.filter((i) => i.status === "removed");
    const flaky = vpItems.filter((i) => i.status === "flaky");
    const unchanged = vpItems.filter((i) => i.status === "unchanged");

    const orientClass = isPortraitViewport(activeViewport) ? "is-portrait" : "is-landscape";
    let html = "";

    const summaryParts = [];
    if (changed.length > 0) {
      summaryParts.push(
        '<span class="gal-summary-changed"><span class="gal-accent-dot" aria-hidden="true"></span>変更 ' + changed.length + "</span>",
      );
    }
    if (added.length > 0) summaryParts.push("<span>追加 " + added.length + "</span>");
    if (removed.length > 0) summaryParts.push("<span>削除 " + removed.length + "</span>");
    if (flaky.length > 0) summaryParts.push("<span>揺れ " + flaky.length + "</span>");
    if (unchanged.length > 0) summaryParts.push("<span>変更なし " + unchanged.length + "</span>");
    if (summaryParts.length === 0) summaryParts.push("<span>該当 0</span>");
    if (data.emptyBase) summaryParts.push("<span>比較元なし</span>");
    if (data.browserMismatch) {
      summaryParts.push(
        "<span>ブラウザ版不一致 (" +
          esc(data.browserMismatch.base) +
          " / " +
          esc(data.browserMismatch.head) +
          ")</span>",
      );
    }

    html += '<p class="gal-summary-line">' + summaryParts.join('<span class="gal-sep"> · </span>') + "</p>";

    let cardSeq = 0;
    if (changed.length > 0) {
      html +=
        '<section class="gal-section">' +
          '<div class="gal-section-head">' +
            '<h2 class="gal-section-title is-changed"><span class="gal-accent-dot" aria-hidden="true"></span>変更<span class="gal-section-count">' + changed.length + "</span></h2>" +
          "</div>" +
          '<div class="gal-compare-list">' +
            changed.map((item) => renderCompareCard(item, cardSeq++)).join("") +
          "</div>" +
        "</section>";
    }

    if (added.length > 0) {
      html +=
        '<section class="gal-section">' +
          '<div class="gal-section-head">' +
            '<h2 class="gal-section-title">追加<span class="gal-section-count">' + added.length + "</span></h2>" +
          "</div>" +
          '<div class="gal-grid ' + orientClass + '">' +
            added.map((item) => renderGridThumbItem(item, item.head.src, true)).join("") +
          "</div>" +
        "</section>";
    }

    if (removed.length > 0) {
      html +=
        '<section class="gal-section">' +
          '<div class="gal-section-head">' +
            '<h2 class="gal-section-title">削除<span class="gal-section-count">' + removed.length + "</span></h2>" +
          "</div>" +
          '<div class="gal-grid ' + orientClass + '">' +
            removed.map((item) => renderGridThumbItem(item, item.base.src, true)).join("") +
          "</div>" +
        "</section>";
    }

    if (vpItems.length === 0) {
      html += '<div class="gal-empty">表示できる画面が無い。</div>';
    }

    if (flaky.length > 0) {
      html +=
        '<details class="gal-details" data-details-kind="flaky"' + (flakyOpen ? " open" : "") + ">" +
          "<summary>揺れ・変更扱い外 (" + flaky.length + ")</summary>" +
          '<div class="gal-details-body gal-compare-list">' +
            flaky.map((item) => renderCompareCard(item, cardSeq++)).join("") +
          "</div>" +
        "</details>";
    }

    if (unchanged.length > 0) {
      html +=
        '<details class="gal-details" data-details-kind="unchanged"' + (unchangedOpen ? " open" : "") + ">" +
          "<summary>変更なし (" + unchanged.length + ")</summary>" +
          '<div class="gal-details-body">' +
            '<div class="gal-grid ' + orientClass + '">' +
              unchanged.map((item) => renderGridThumbItem(item, item.head.src, true)).join("") +
            "</div>" +
          "</div>" +
        "</details>";
    }

    return html;
  }

  function renderFooterHtml() {
    const line1 = [];
    if (data.generatedAt) line1.push("生成: " + formatTimestamp(data.generatedAt));
    if (data.browser?.version) line1.push("Chromium " + data.browser.version);

    const notes = [];
    if (data.mode === "compare" && data.flakeCheck === false) {
      notes.push("揺れ検知（2回目再撮影）は未実施（比較元 Storybook が未指定）");
    }

    return (
      '<footer class="gal-footer">' +
        (line1.length > 0 ? "<div>" + esc(line1.join(" · ")) + "</div>" : "") +
        notes.map((n) => "<div>" + esc(n) + "</div>").join("") +
      "</footer>"
    );
  }

  function renderModalHtml() {
    if (!modalState) return "";
    const item = (data.entries || []).find((e) => e.key === modalState.key);
    if (!item) return "";
    const sbUrl = storybookHref(item.storyId, item.viewport);
    const hasPair = data.mode === "compare" && (item.status === "changed" || item.status === "flaky");
    const orientClass = isPortraitViewport(item.viewport) ? "is-portrait" : "is-landscape";

    let modalBody = "";
    if (hasPair) {
      if (modalState.view === "slider") {
        modalBody = buildSliderHtml(
          item.base.src,
          item.head.src,
          item.name + " Base",
          item.name + " Head",
          50,
          "modal-" + item.key,
        );
      } else {
        modalBody =
          '<div class="gal-side-by-side ' + orientClass + '" style="width: 100%;">' +
            '<div class="gal-pane"><div class="gal-pane-label"><span>Base</span><span>' + item.base.width + "×" + item.base.height + '</span></div><img class="gal-modal-single-img" src="' + esc(item.base.src) + '" alt="Base" /></div>' +
            '<div class="gal-pane"><div class="gal-pane-label"><span>Diff</span><span>' + esc(item.diffPixels + " px") + '</span></div><img class="gal-modal-single-img" src="' + esc(item.diff.src) + '" alt="Diff" /></div>' +
            '<div class="gal-pane"><div class="gal-pane-label"><span>Head</span><span>' + item.head.width + "×" + item.head.height + '</span></div><img class="gal-modal-single-img" src="' + esc(item.head.src) + '" alt="Head" /></div>' +
          "</div>";
      }
    } else {
      const imgSrc = data.mode === "compare"
        ? (item.head ? item.head.src : item.base.src)
        : item.src;
      modalBody = '<img class="gal-modal-single-img" src="' + esc(imgSrc) + '" alt="' + esc(item.name) + '" />';
    }

    return (
      '<div class="gal-modal-backdrop" role="dialog" aria-modal="true" aria-label="画像拡大">' +
        '<div class="gal-modal-bar">' +
          '<div class="gal-modal-title">' + esc(item.title) + " / " + esc(item.name) + " (" + esc(item.viewport) + ")</div>" +
          '<div class="gal-modal-actions">' +
            (hasPair
              ? '<div class="gal-seg">' +
                  '<button type="button" class="gal-seg-btn ' + (modalState.view === "side-by-side" ? "is-active" : "") + '" data-modal-view="side-by-side">並べて</button>' +
                  '<button type="button" class="gal-seg-btn ' + (modalState.view === "slider" ? "is-active" : "") + '" data-modal-view="slider">スライド</button>' +
                "</div>"
              : "") +
            '<a class="gal-sb-link" href="' + esc(sbUrl) + '" target="_blank" rel="noopener noreferrer">Storybook で開く</a>' +
            '<button type="button" class="gal-btn" data-modal-close="1">閉じる</button>' +
          "</div>" +
        "</div>" +
        '<div class="gal-modal-body">' + modalBody + "</div>" +
      "</div>"
    );
  }

  const tabsHtml = viewports
    .map(function (vp) {
      return (
        '<button type="button" class="gal-tab ' + (vp.name === activeViewport ? "is-active" : "") + '" data-vp="' + esc(vp.name) + '" title="' + vp.width + "×" + vp.height + '">' +
          esc(vp.label || vp.name) +
        "</button>"
      );
    })
    .join("");

  const searchIconSvg =
    '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' +
      '<circle cx="11" cy="11" r="7"></circle>' +
      '<line x1="21" y1="21" x2="16.65" y2="16.65"></line>' +
    "</svg>";

  root.innerHTML =
    '<header class="gal-header">' +
      '<div class="gal-header-row1">' +
        '<h1 class="gal-title">' + esc(data.title || "Storybook Gallery") + "</h1>" +
        '<div class="gal-header-right">' +
          '<span id="gal-screen-count" class="gal-screen-count"></span>' +
          '<button id="gal-search-toggle" type="button" class="gal-icon-btn" aria-label="絞り込み" aria-expanded="false">' + searchIconSvg + "</button>" +
        "</div>" +
      "</div>" +
      '<div class="gal-header-row2">' +
        '<div class="gal-tabs" role="tablist">' + tabsHtml + "</div>" +
      "</div>" +
      '<div id="gal-search-row" class="gal-search-row" hidden>' +
        '<input id="gal-search-input" class="gal-search" type="search" placeholder="ストーリー名で絞り込み…" value="' + esc(filterText) + '" />' +
        '<button id="gal-search-clear" type="button" class="gal-search-clear">閉じる</button>' +
      "</div>" +
    "</header>" +
    '<main id="gal-main"></main>' +
    renderFooterHtml() +
    '<div id="gal-modal-host"></div>';

  const mainEl = document.getElementById("gal-main");
  const modalHostEl = document.getElementById("gal-modal-host");
  const countEl = document.getElementById("gal-screen-count");
  const searchToggleBtn = document.getElementById("gal-search-toggle");
  const searchRowEl = document.getElementById("gal-search-row");
  const searchInput = document.getElementById("gal-search-input");
  const searchClearBtn = document.getElementById("gal-search-clear");

  function syncHeaderState() {
    root.querySelectorAll("[data-vp]").forEach(function (btn) {
      btn.classList.toggle("is-active", btn.getAttribute("data-vp") === activeViewport);
    });
    const allVp = (data.entries || []).filter((item) => item.viewport === activeViewport);
    const filteredVp = allVp.filter(matchesFilter);
    if (countEl) {
      countEl.textContent = filterText.trim() !== ""
        ? filteredVp.length + " / " + allVp.length + " 画面"
        : allVp.length + " 画面";
    }
    if (searchRowEl && searchToggleBtn) {
      const visible = searchOpen || filterText !== "";
      searchRowEl.hidden = !visible;
      searchToggleBtn.setAttribute("aria-expanded", visible ? "true" : "false");
    }
    if (searchClearBtn) {
      searchClearBtn.textContent = filterText !== "" ? "クリア" : "閉じる";
    }
  }

  function renderModal() {
    modalHostEl.innerHTML = renderModalHtml();
    wireSliders(modalHostEl);

    modalHostEl.querySelectorAll("[data-modal-view]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        if (!modalState) return;
        modalState.view = btn.getAttribute("data-modal-view");
        renderModal();
      });
    });

    modalHostEl.querySelectorAll("[data-modal-close]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        modalState = null;
        renderModal();
      });
    });

    const backdrop = modalHostEl.querySelector(".gal-modal-backdrop");
    if (backdrop) {
      backdrop.addEventListener("click", function (e) {
        if (e.target === backdrop) {
          modalState = null;
          renderModal();
        }
      });
    }
  }

  function renderMain() {
    mainEl.innerHTML = data.mode === "compare" ? renderCompareMode() : renderSingleMode();
    wireSliders(mainEl);

    mainEl.querySelectorAll("[data-open-entry]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        const key = btn.getAttribute("data-open-entry");
        modalState = {
          key,
          view: getCardView(key),
        };
        renderModal();
      });
    });

    mainEl.querySelectorAll("[data-card-view-key]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        const key = btn.getAttribute("data-card-view-key");
        const nextView = btn.getAttribute("data-card-view");
        if (!key || !nextView) return;
        cardViews.set(key, nextView);
        renderMain();
      });
    });

    mainEl.querySelectorAll("details[data-details-kind]").forEach(function (el) {
      el.addEventListener("toggle", function () {
        const kind = el.getAttribute("data-details-kind");
        if (kind === "flaky") flakyOpen = el.open;
        if (kind === "unchanged") unchangedOpen = el.open;
      });
    });
  }

  root.querySelectorAll("[data-vp]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      activeViewport = btn.getAttribute("data-vp");
      syncHeaderState();
      renderMain();
    });
  });

  if (searchToggleBtn && searchInput) {
    searchToggleBtn.addEventListener("click", function () {
      searchOpen = !searchOpen;
      if (!searchOpen && filterText !== "") {
        filterText = "";
        searchInput.value = "";
        renderMain();
      }
      syncHeaderState();
      if (searchOpen) searchInput.focus();
    });
  }

  if (searchInput) {
    searchInput.addEventListener("input", function (e) {
      filterText = e.target.value;
      if (filterText !== "") searchOpen = true;
      syncHeaderState();
      renderMain();
    });
  }

  if (searchClearBtn && searchInput) {
    searchClearBtn.addEventListener("click", function () {
      if (filterText !== "") {
        filterText = "";
        searchInput.value = "";
        searchOpen = false;
        syncHeaderState();
        renderMain();
      } else {
        searchOpen = false;
        syncHeaderState();
      }
    });
  }

  window.addEventListener("keydown", function (e) {
    if (e.key === "Escape" && modalState) {
      modalState = null;
      renderModal();
    }
  });

  syncHeaderState();
  renderMain();
  renderModal();
})();
