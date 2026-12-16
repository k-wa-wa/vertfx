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
  let compareView = "side-by-side";
  let modalState = null;
  let flakyOpen = true;
  let unchangedOpen = false;

  function esc(str) {
    return String(str)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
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

  function viewportDiffBadgeCount(vpName) {
    if (data.mode !== "compare") return 0;
    let count = 0;
    for (const item of data.entries || []) {
      if (item.viewport === vpName && (item.status === "changed" || item.status === "added" || item.status === "removed")) {
        count += 1;
      }
    }
    return count;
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
          "<span>Base（左）</span>" +
          '<input class="gal-slider-range" type="range" min="0" max="100" value="' + pct + '" aria-label="比較位置" />' +
          "<span>Head（右）</span>" +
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

  function renderCompareCard(item, idx) {
    const sbUrl = storybookHref(item.storyId, item.viewport);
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
    if (item.status === "changed" || item.status === "flaky") {
      if (compareView === "slider") {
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
          '<div class="gal-side-by-side">' +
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
    } else if (item.status === "added" || item.status === "unchanged") {
      bodyHtml =
        '<button type="button" class="gal-thumb-btn" data-open-entry="' + esc(item.key) + '">' +
          '<img src="' + esc(item.head.src) + '" alt="' + esc(item.name) + '" loading="lazy" />' +
        "</button>";
    } else if (item.status === "removed") {
      bodyHtml =
        '<button type="button" class="gal-thumb-btn" data-open-entry="' + esc(item.key) + '">' +
          '<img src="' + esc(item.base.src) + '" alt="' + esc(item.name) + '" loading="lazy" />' +
        "</button>";
    }

    return (
      '<article class="gal-card">' +
        '<div class="gal-card-head">' +
          '<div class="gal-card-title-wrap">' +
            '<div class="gal-card-group">' + esc(item.title) + "</div>" +
            '<div class="gal-card-name">' + esc(item.name) + "</div>" +
          "</div>" +
          '<div class="gal-card-actions">' +
            '<span class="gal-status ' + esc(item.status) + '">' + esc(item.status) + "</span>" +
            '<a class="gal-link-btn" href="' + esc(sbUrl) + '" target="_blank" rel="noopener noreferrer">Storybook で開く</a>' +
          "</div>" +
        "</div>" +
        bodyHtml +
        '<div class="gal-card-foot">' +
          "<span>" + esc(metaParts.join(" · ")) + "</span>" +
          '<button type="button" class="gal-btn" data-open-entry="' + esc(item.key) + '">拡大</button>' +
        "</div>" +
      "</article>"
    );
  }

  function renderSingleMode() {
    const items = (data.entries || []).filter(function (item) {
      return item.viewport === activeViewport && matchesFilter(item);
    });
    if (items.length === 0) {
      return '<div class="gal-empty">表示できるストーリーが無い。</div>';
    }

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
            '<h2 class="gal-section-title">' + esc(groupTitle) + "（" + groupItems.length + "）</h2>" +
          "</div>" +
          '<div class="gal-grid">' +
            groupItems
              .map(function (item) {
                const sbUrl = storybookHref(item.storyId, item.viewport);
                return (
                  '<article class="gal-card">' +
                    '<div class="gal-card-head">' +
                      '<div class="gal-card-title-wrap">' +
                        '<div class="gal-card-name">' + esc(item.name) + "</div>" +
                      "</div>" +
                      '<a class="gal-link-btn" href="' + esc(sbUrl) + '" target="_blank" rel="noopener noreferrer">Storybook で開く</a>' +
                    "</div>" +
                    '<button type="button" class="gal-thumb-btn" data-open-entry="' + esc(item.key) + '">' +
                      '<img src="' + esc(item.src) + '" alt="' + esc(item.name) + '" loading="lazy" />' +
                    "</button>" +
                    '<div class="gal-card-foot">' +
                      "<span>" + item.width + "×" + item.height + "</span>" +
                      '<button type="button" class="gal-btn" data-open-entry="' + esc(item.key) + '">拡大</button>' +
                    "</div>" +
                  "</article>"
                );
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

    let html = "";

    const banners = [];
    if (data.browserMismatch) {
      banners.push(
        "ブラウザ版の不一致を検知: base (" +
          esc(data.browserMismatch.base) +
          ") vs head (" +
          esc(data.browserMismatch.head) +
          ")",
      );
    }
    if (data.flakeCheck === false) {
      banners.push("揺れ検知（2 回目再撮影）は未実施である（比較元 Storybook が未指定）。");
    }
    if (data.emptyBase) {
      banners.push("base 側に Storybook が存在しないため、全件 Added として表示している。");
    }
    if (banners.length > 0) {
      html +=
        '<div class="gal-banners">' +
        banners.map((b) => '<div class="gal-banner">' + b + "</div>").join("") +
        "</div>";
    }

    html +=
      '<div class="gal-summary">' +
        '<span class="gal-stat-pill is-changed">Changed: ' + changed.length + "</span>" +
        '<span class="gal-stat-pill is-added">Added: ' + added.length + "</span>" +
        '<span class="gal-stat-pill is-removed">Removed: ' + removed.length + "</span>" +
        '<span class="gal-stat-pill is-flaky">Flaky: ' + flaky.length + "</span>" +
        '<span class="gal-stat-pill is-unchanged">Unchanged: ' + unchanged.length + "</span>" +
      "</div>";

    const priorityGroups = [
      { title: "Changed（変わった画面）", items: changed, layout: "list" },
      { title: "Added（増えた画面）", items: added, layout: "grid" },
      { title: "Removed（消えた画面）", items: removed, layout: "grid" },
    ];

    let cardSeq = 0;
    for (const grp of priorityGroups) {
      if (grp.items.length === 0) continue;
      html +=
        '<section class="gal-section">' +
          '<div class="gal-section-head">' +
            '<h2 class="gal-section-title">' + esc(grp.title) + " (" + grp.items.length + ")</h2>" +
          "</div>" +
          '<div class="' + (grp.layout === "list" ? "gal-compare-list" : "gal-grid") + '">' +
            grp.items.map((item) => renderCompareCard(item, cardSeq++)).join("") +
          "</div>" +
        "</section>";
    }

    if (changed.length === 0 && added.length === 0 && removed.length === 0) {
      html += '<section class="gal-section"><div class="gal-empty">この画面幅では Changed / Added / Removed は 0 件である。</div></section>';
    }

    if (flaky.length > 0) {
      html +=
        '<details class="gal-details" data-details-kind="flaky"' + (flakyOpen ? " open" : "") + ">" +
          "<summary>Flaky（揺れる画面・変更扱い外） (" + flaky.length + ")</summary>" +
          '<div class="gal-details-body gal-compare-list">' +
            flaky.map((item) => renderCompareCard(item, cardSeq++)).join("") +
          "</div>" +
        "</details>";
    }

    html +=
      '<details class="gal-details" data-details-kind="unchanged"' + (unchangedOpen ? " open" : "") + ">" +
        "<summary>Unchanged（変わらなかった画面） (" + unchanged.length + ") — クリックで展開</summary>" +
        '<div class="gal-details-body">' +
          (unchanged.length > 0
            ? '<div class="gal-grid">' + unchanged.map((item) => renderCompareCard(item, cardSeq++)).join("") + "</div>"
            : '<div class="gal-empty">Unchanged は 0 件である。</div>') +
        "</div>" +
      "</details>";

    return html;
  }

  function renderModalHtml() {
    if (!modalState) return "";
    const item = (data.entries || []).find((e) => e.key === modalState.key);
    if (!item) return "";
    const sbUrl = storybookHref(item.storyId, item.viewport);
    const hasPair = data.mode === "compare" && (item.status === "changed" || item.status === "flaky");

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
          '<div class="gal-side-by-side" style="width: 100%;">' +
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
                  '<button type="button" class="gal-seg-btn ' + (modalState.view === "side-by-side" ? "is-active" : "") + '" data-modal-view="side-by-side">並べて表示</button>' +
                  '<button type="button" class="gal-seg-btn ' + (modalState.view === "slider" ? "is-active" : "") + '" data-modal-view="slider">スライド</button>' +
                "</div>"
              : "") +
            '<a class="gal-link-btn" href="' + esc(sbUrl) + '" target="_blank" rel="noopener noreferrer">Storybook で開く</a>' +
            '<button type="button" class="gal-btn" data-modal-close="1">閉じる</button>' +
          "</div>" +
        "</div>" +
        '<div class="gal-modal-body">' + modalBody + "</div>" +
      "</div>"
    );
  }

  const tabsHtml = viewports
    .map(function (vp) {
      const badgeCount = viewportDiffBadgeCount(vp.name);
      return (
        '<button type="button" class="gal-tab ' + (vp.name === activeViewport ? "is-active" : "") + '" data-vp="' + esc(vp.name) + '">' +
          "<span>" + esc(vp.label || vp.name) + "</span>" +
          '<span class="gal-tab-dim">' + vp.width + "×" + vp.height + "</span>" +
          (badgeCount > 0 ? '<span class="gal-tab-badge">' + badgeCount + "</span>" : "") +
        "</button>"
      );
    })
    .join("");

  const compareSwitchHtml =
    data.mode === "compare"
      ? '<div class="gal-seg" role="group" aria-label="比較表示切替">' +
          '<button type="button" class="gal-seg-btn ' + (compareView === "side-by-side" ? "is-active" : "") + '" data-cmp-view="side-by-side">並べて表示</button>' +
          '<button type="button" class="gal-seg-btn ' + (compareView === "slider" ? "is-active" : "") + '" data-cmp-view="slider">スライドで見比べる</button>' +
        "</div>"
      : "";

  root.innerHTML =
    '<header class="gal-header">' +
      '<div class="gal-header-top">' +
        '<div class="gal-title-row">' +
          '<h1 class="gal-title">' + esc(data.title || "Storybook Gallery") + "</h1>" +
          '<span class="gal-mode-badge">' + (data.mode === "compare" ? "Compare" : "Single") + "</span>" +
        "</div>" +
        '<div class="gal-meta-line">' +
          "生成: " + esc(data.generatedAt) +
          (data.browser?.version ? " · Chromium " + esc(data.browser.version) : "") +
        "</div>" +
      "</div>" +
      '<div class="gal-controls">' +
        '<div class="gal-tabs" role="tablist">' + tabsHtml + "</div>" +
        '<div class="gal-right-tools">' +
          compareSwitchHtml +
          '<input id="gal-search-input" class="gal-search" type="search" placeholder="ストーリー名で絞り込み…" value="' + esc(filterText) + '" />' +
        "</div>" +
      "</div>" +
    "</header>" +
    '<main id="gal-main"></main>' +
    '<div id="gal-modal-host"></div>';

  const mainEl = document.getElementById("gal-main");
  const modalHostEl = document.getElementById("gal-modal-host");

  function syncHeaderState() {
    root.querySelectorAll("[data-vp]").forEach(function (btn) {
      btn.classList.toggle("is-active", btn.getAttribute("data-vp") === activeViewport);
    });
    root.querySelectorAll("[data-cmp-view]").forEach(function (btn) {
      btn.classList.toggle("is-active", btn.getAttribute("data-cmp-view") === compareView);
    });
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
        modalState = {
          key: btn.getAttribute("data-open-entry"),
          view: compareView,
        };
        renderModal();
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

  root.querySelectorAll("[data-cmp-view]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      compareView = btn.getAttribute("data-cmp-view");
      syncHeaderState();
      renderMain();
    });
  });

  const searchInput = document.getElementById("gal-search-input");
  if (searchInput) {
    searchInput.addEventListener("input", function (e) {
      filterText = e.target.value;
      renderMain();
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
