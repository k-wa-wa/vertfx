// 実際の配信バイナリと Chromium で、配線画面の操作が互いに干渉しないことを確かめる。
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { test } from "node:test";
import { setTimeout as delay } from "node:timers/promises";
import { launchResolvedChromium } from "./lib.mjs";

async function startServer(t, extraNodes = []) {
  const dir = await mkdtemp(join(tmpdir(), "vertfx-canvas-"));
  const libraryPath = join(dir, "library.json");
  const node = (id, kind, x, port, params) => ({
    id, kind, x, y: 240, port, params, bypass: false, sample: kind === "input" ? "riff1" : "",
  });
  const nodes = [
    node("n1", "input", 40, "wav", { input_db: 0 }),
    node("n2", "output", 420, "browser", { master_db: 0 }),
    node("n3", "ts808", 255, "", { drive: 0.5, level: 0.7, tone: 0.5 }),
    { ...node("n4", "switcher", 150, "", { loop1: 0, loop2: 0, loop3: 0, loop4: 0 }), y: 520 },
    ...extraNodes,
  ];
  await writeFile(libraryPath, JSON.stringify({
    version: 3,
    next_id: 4,
    position: { patch: "p1", scene: "s1" },
    patches: [{
      id: "p1",
      name: "パッチ 1",
      nodes,
      cables: [],
      scenes: [{
        id: "s1",
        name: "シーン 1",
        color: "blue",
        nodes: Object.fromEntries(nodes.map((n) => [n.id, { bypass: n.bypass, params: n.params }])),
      }],
    }],
  }));

  const bin = join(process.env.CARGO_TARGET_DIR ?? "target", "release", "vertfx");
  const server = spawn(bin, ["serve", "--listen", "127.0.0.1:0", "--state-dir", dir], {
    env: { ...process.env, VERTFX_WIFI_FAKE: "client", VERTFX_SYSTEM_FAKE: "1", NO_COLOR: "1" },
    stdio: ["ignore", "pipe", "inherit"],
  });
  t.after(async () => {
    if (server.pid && server.exitCode === null && !server.signalCode) {
      const exited = once(server, "exit");
      server.kill();
      await exited;
    }
    await rm(dir, { recursive: true, force: true });
  });
  await once(server, "spawn");
  const lines = createInterface({ input: server.stdout });
  const timeout = setTimeout(() => lines.close(), 30000);
  try {
    for await (const line of lines) {
      const url = line.match(/http:\/\/127\.0\.0\.1:\d+\//);
      if (url) return url[0];
    }
    assert.fail("vertfx の待ち受けを確認できなかった");
  } finally {
    clearTimeout(timeout);
    lines.close();
    server.stdout.resume();
  }
}

async function point(locator, x = 0.5, y = 0.5) {
  const box = await locator.boundingBox();
  assert.ok(box, `操作対象が見えない: ${locator}`);
  return { x: box.x + box.width * x, y: box.y + box.height * y };
}

// DOM の合成イベントではパンやピンチを検証できないので、ブラウザへ入力する。
async function gestures(page, touch) {
  const cdp = await page.context().newCDPSession(page);
  const send = (type, ...touchPoints) => cdp.send("Input.dispatchTouchEvent", { type, touchPoints });
  async function stroke({ x, y }, dx, dy, whileDown, beforeMove) {
    if (touch) {
      await send("touchStart", { x, y });
      await beforeMove?.();
      for (let i = 1; i <= 10 && (dx || dy); i++) {
        await send("touchMove", { x: x + dx * i / 10, y: y + dy * i / 10 });
      }
    } else {
      await page.mouse.move(x, y);
      await page.mouse.down();
      await beforeMove?.();
      if (dx || dy) await page.mouse.move(x + dx, y + dy, { steps: 10 });
    }
    await whileDown?.();
    if (touch) await send("touchEnd");
    else await page.mouse.up();
    // Chromium ではスワイプ直後のタップで click が出ないことがある。
    // 各操作を独立して検査するため、指を離してから次の操作まで間隔を取る。
    if (touch && (dx || dy)) await delay(350);
    // 指を離した後のクリックと React Flow の描画を待つ。
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  }
  async function zoom({ x, y }) {
    if (!touch) {
      await page.mouse.move(x, y);
      await page.mouse.wheel(0, -150);
      return;
    }
    for (let i = 0; i <= 10; i++) {
      await send(i ? "touchMove" : "touchStart",
        { id: 0, x, y: y + i * 4 }, { id: 1, x, y: y - 90 - i * 4 });
    }
    await send("touchEnd");
  }
  return { stroke, zoom, tap: locator => touch ? locator.tap() : locator.click() };
}

for (const touch of [false, true]) {
  test(`配線画面の操作（${touch ? "タッチ" : "マウス"}）`, { timeout: 90000 }, async t => {
    const url = await startServer(t);
    const { browser } = await launchResolvedChromium();
    t.after(() => browser.close());
    const page = await browser.newPage({
      viewport: touch ? { width: 390, height: 844 } : { width: 1280, height: 760 },
      hasTouch: touch, isMobile: touch,
    });
    page.setDefaultTimeout(5000);
    const errors = [];
    page.on("pageerror", error => errors.push(error.message));
    const { stroke, tap, zoom } = await gestures(page, touch);
    await page.goto(url);
    const pedal = page.locator(".product-ts808");
    const knob = pedal.getByRole("slider", { name: "OVERDRIVE" });
    const foot = pedal.locator(".pedal-footswitch");
    const hand = page.getByRole("button", { name: "配置モード" });
    const close = page.getByRole("button", { name: "パネルを閉じる" });
    const head = () => point(pedal, 0.86, 0.065);
    const view = () => page.locator(".react-flow__viewport").evaluate(el => el.style.transform);
    const expectAttr = (el, key, value) => el.and(page.locator(`[${key}="${value}"]`)).waitFor();
    await knob.waitFor();
    await page.waitForFunction(() => document.querySelector(".react-flow__viewport").style.transform.includes("translate("));
    const initial = await view();
    const origin = await head();
    const loop = page.locator(".switcher-foot").first();
    // モードを切り替えずに、筐体・フットスイッチ・入出力・スイッチャーのどこからでも動かせる。
    // 動かした後のクリックで、面板・ON/OFF・再生・ループが切り替わってはいけない。
    for (const [name, grip, box] of [
      ["筐体", head, pedal],
      ["フットスイッチ", () => point(foot), pedal],
      ["入力", () => point(page.locator(".tone-io").first(), 0.5, 0.15), page.locator(".tone-io").first()],
      ["スイッチャーの筐体", () => point(page.locator(".switcher-title")), page.locator(".switcher-node")],
      ["スイッチャーのフットスイッチ", () => point(loop), page.locator(".switcher-node")],
    ]) {
      const before = await point(box);
      await stroke(await grip(), 0, 40);
      const moved = (await point(box)).y - before.y;
      // タッチでは、Chromium が動き始めの約 16px をタップの遊びとして捨てる。
      assert.ok(moved > 20, `${name}を掴んでも動かない（${moved}px）`);
      assert.equal(await view(), initial, `${name}を引くと画面が動いた`);
      await stroke(await grip(), 0, -40);
      assert.ok(Math.abs((await point(box)).y - before.y) < 2, `${name}が元の位置へ戻らない`);
    }
    assert.equal(await close.count(), 0, "ドラッグで面板が開いた");
    await expectAttr(foot, "aria-pressed", "true");
    await expectAttr(loop, "aria-pressed", "false");
    await tap(loop);
    await expectAttr(loop, "aria-pressed", "true");

    await stroke({ x: 60, y: 120 }, 30, 40);
    assert.notEqual(await view(), initial, "背景を引いても画面が動かない");
    await tap(page.getByRole("button", { name: "全体を表示" }));
    await page.waitForFunction(value => document.querySelector(".react-flow__viewport").style.transform === value, initial);

    await stroke(await head(), 0, 0, () => close.waitFor());
    await tap(close);
    await close.waitFor({ state: "hidden" });

    // フットスイッチの長押しでも面板を開く。指を離しても ON/OFF とループは切り替わらない。
    const power = page.getByRole("button", { name: "TS808 の電源" });
    await stroke(await point(loop), 0, 0, () => close.waitFor());
    await tap(close);
    await close.waitFor({ state: "hidden" });
    await stroke(await point(foot), 0, 0, () => close.waitFor());
    // 長押しで切り替わっていれば、電源アイコンを押した後の状態が逆になる。
    await tap(power);
    await expectAttr(power, "aria-pressed", "false");
    await expectAttr(foot, "aria-pressed", "false");
    await tap(power);
    await expectAttr(power, "aria-pressed", "true");
    await expectAttr(foot, "aria-pressed", "true");
    await expectAttr(loop, "aria-pressed", "true");
    await tap(close);
    await close.waitFor({ state: "hidden" });

    // 動かしてから押し続けても、長押しとして扱わない。
    await stroke(await point(foot), 0, 40, () => delay(600));
    assert.equal(await close.count(), 0, "フットスイッチを引いて止めると面板が開いた");
    await stroke(await point(foot), 0, -40);
    await expectAttr(foot, "aria-pressed", "true");

    const popup = page.locator(".knob-zoom");
    // タッチの座標は float32 で持たれるので、端数の位置から引くと値に誤差が乗る。整数の位置から引く
    const grip = await point(knob, 0.5, 0.28);
    await stroke({ x: Math.round(grip.x), y: Math.round(grip.y) }, 0, -40, () => popup.waitFor());
    await popup.waitFor({ state: "hidden" });
    await expectAttr(knob, "aria-valuenow", "0.7");
    await expectAttr(foot, "aria-pressed", "true");
    await tap(foot);
    await expectAttr(foot, "aria-pressed", "false");
    await tap(foot);
    await expectAttr(foot, "aria-pressed", "true");

    await tap(page.locator(".tone-io .pedal-handle-out"));
    await tap(pedal.locator(".pedal-handle-in"));
    const edges = page.locator(".react-flow__edge");
    await edges.first().waitFor();
    await tap(hand);
    await knob.waitFor({ state: "hidden" });
    await tap(pedal.locator(".pedal-handle-out"));
    await tap(page.locator(".tone-io .pedal-handle-in"));
    await edges.nth(1).waitFor();

    await stroke(await point(pedal.locator(".pedal-knob").first()), 0, 70);
    assert.ok((await head()).y > origin.y + 30, "配置中につまみを掴んでも動かない");
    assert.equal(await view(), initial, "機材移動で画面も動いた");
    // 配置中はスイッチの位置を押しても、入力は筐体が受け取る。
    await stroke(await point(foot), 0, 0);
    await tap(hand);
    await expectAttr(knob, "aria-valuenow", "0.7");
    await expectAttr(foot, "aria-pressed", "true");
    const width = (await pedal.boundingBox()).width;
    await zoom(await head());
    await page.waitForFunction(w => document.querySelector(".product-ts808").getBoundingClientRect().width > w + 1, width);

    // 面板のゴミ箱のアイコンで機材を消すと、面板も閉じる。
    await stroke(await head(), 0, 0, () => close.waitFor());
    await tap(page.getByRole("button", { name: "エフェクトを削除" }));
    await pedal.waitFor({ state: "detached" });
    await close.waitFor({ state: "hidden" });

    // 長押しで面板を開いたまま右下へ動かしても、消さずに動かすだけにする。
    const switcher = page.locator(".switcher-node");
    const trash = page.locator(".trash-zone");
    const toTrash = async (beforeMove) => {
      const grip = await point(page.locator(".switcher-title"));
      const goal = await point(trash);
      await stroke(grip, goal.x - grip.x, goal.y - grip.y, undefined, beforeMove);
    };
    await tap(page.getByRole("button", { name: "全体を表示" }));
    await delay(400);
    const placed = await point(switcher);
    await toTrash(() => close.waitFor());
    const carried = await point(switcher);
    assert.ok(Math.hypot(carried.x - placed.x, carried.y - placed.y) > 20, "面板を開いたまま動かせない");
    await tap(close);
    await close.waitFor({ state: "hidden" });
    // 面板を開いていなければ、右下のゴミ箱へ引いて消せる。
    await tap(page.getByRole("button", { name: "全体を表示" }));
    await delay(400);
    await toTrash();
    await switcher.waitFor({ state: "detached" });
    assert.deepEqual(errors, []);
  });
}

for (const touch of [false, true]) {
  test(`WAV の再生位置（${touch ? "タッチ" : "マウス"}）`, { timeout: 60000 }, async t => {
    const url = await startServer(t);
    const { browser } = await launchResolvedChromium();
    t.after(() => browser.close());
    const page = await browser.newPage({
      viewport: touch ? { width: 390, height: 844 } : { width: 1280, height: 760 },
      hasTouch: touch, isMobile: touch,
    });
    page.setDefaultTimeout(5000);
    await page.goto(url);
    const { stroke, tap } = await gestures(page, touch);
    const bar = page.getByRole("slider", { name: "再生位置" });
    const head = page.locator(".tone-io .pedal-node-title").first();
    await head.waitFor();
    await stroke(await point(head), 0, 0, () => bar.waitFor());
    const panel = page.locator(".inspector");
    await panel.evaluate(el => Promise.all(el.getAnimations().map(a => a.finished)));
    const ratio = () => bar.evaluate(el => Number(el.ariaValueNow) / Number(el.ariaValueMax));
    const near = async (want, what) => {
      const got = await ratio();
      assert.ok(Math.abs(got - want) < 0.06, `${what}: ${got}（${want} のはず）`);
    };

    // サーバーは WAV を OFF で始める。誰も聴いていなくても、押した所・引いた所へ動き、そこに留まる。
    await stroke(await point(bar, 0.6), 0, 0);
    await delay(700);
    await near(0.6, "押した位置に留まらない");
    const width = (await bar.boundingBox()).width;
    await stroke(await point(bar, 0.6), -width * 0.4, 0, () => near(0.2, "引いている間に付いてこない"));
    await delay(700);
    await near(0.2, "離した位置に留まらない");

    // 出力が OFF のままでも、入力を ON にすれば進む。
    const before = await ratio();
    await tap(page.getByRole("button", { name: "INPUT の電源" }));
    await delay(1200);
    assert.ok(await ratio() > before + 0.05, "聴いていないと再生位置が進まない");
  });
}

test("通常の動きで面板の切り替え・閉じる途中の再選択・連続 Esc を検査する", async t => {
  const url = await startServer(t);
  const { browser } = await launchResolvedChromium();
  t.after(() => browser.close());
  const page = await browser.newPage({
    viewport: { width: 390, height: 844 },
    reducedMotion: "no-preference",
  });
  page.setDefaultTimeout(5000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.goto(url);
  const { stroke } = await gestures(page, false);
  const panel = page.locator(".inspector");
  const close = page.getByRole("button", { name: "パネルを閉じる" });
  const loop = page.locator(".switcher-foot").first();
  await loop.waitFor();

  for (const closing of [false, true]) {
    await stroke(await point(loop), 0, 0, () => close.waitFor());
    await panel.evaluate(el => Promise.all(el.getAnimations().map(a => a.finished)));
    // 別の機材を長押しする。閉じる場合は、長押しが決まる前に閉じ始め、途中で開き直させる。
    const result = await panel.evaluate(async (el, closing) => {
      const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
      const body = el.querySelector(".inspector-body");
      const head = document.querySelector(".product-ts808 .pedal-node-head");
      const press = type => head.dispatchEvent(new PointerEvent(type, { bubbles: true, isPrimary: true }));
      press("pointerdown");
      let state = el.parentElement.dataset.state;
      let pointerEvents;
      if (closing) {
        await wait(300);
        el.querySelector('[aria-label="パネルを閉じる"]').click();
        await Promise.resolve();
        state = el.parentElement.dataset.state;
        pointerEvents = getComputedStyle(el).pointerEvents;
        // 閉じる動きは長押しの判定より短いので、長押しが決まるまで止めておく。
        for (const animation of el.getAnimations()) animation.pause();
      }
      const limit = performance.now() + 2000;
      while (body.isConnected && performance.now() < limit) await wait(5);
      const result = {
        state, pointerEvents, samePanel: el.isConnected, oldBody: body.isConnected,
        animations: el.getAnimations().length,
      };
      press("pointerup");
      return result;
    }, closing);
    assert.equal(result.state, closing ? "exiting" : "open");
    assert.ok(result.samePanel, "面板の外枠が作り直された");
    if (closing) {
      assert.equal(result.pointerEvents, "none");
    } else {
      assert.equal(result.animations, 0, "機材の切り替えで面板が入り直した");
    }
    assert.equal(result.oldBody, false);
    await page.getByRole("complementary", { name: "TS808 の操作パネル" }).waitFor();
    await close.click();
    await panel.waitFor({ state: "detached" });
  }

  await page.getByRole("button", { name: "設定" }).click();
  await page.getByRole("button", { name: /^Wi-Fi/ }).click();
  await page.getByLabel("Wi-Fi モード").selectOption("ap");
  await page.getByRole("dialog", { name: "アクセスポイントに切り替えますか？" }).waitFor();
  const result = await page.evaluate(async () => {
    const settings = document.querySelector(".settings-overlay");
    const wifi = document.querySelector('[data-elevated="true"]');
    const escape = () => !window.dispatchEvent(new KeyboardEvent("keydown", {
      key: "Escape", cancelable: true,
    }));
    const closedWifi = escape();
    await Promise.resolve();
    const wifiState = wifi.dataset.state;
    const settingsRole = settings.getAttribute("role");
    const closedSettings = escape();
    await Promise.resolve();
    return {
      closedWifi, wifiState, settingsRole, closedSettings,
      state: settings.parentElement.dataset.state,
      role: settings.getAttribute("role"), modal: settings.getAttribute("aria-modal"),
      handledAgain: escape(),
    };
  });
  assert.deepEqual(result, {
    closedWifi: true, wifiState: "exiting", settingsRole: "dialog", closedSettings: true,
    state: "exiting", role: null, modal: null, handledAgain: false,
  });
  await page.locator(".settings-overlay, .nui-modal-backdrop").first().waitFor({ state: "detached" });
  assert.deepEqual(errors, []);
});

for (const touch of [false, true]) {
  test(`NAM のチャンネル（${touch ? "タッチ" : "マウス"}）`, { timeout: 60000 }, async t => {
    // channel を持たない箱は、既定の CLEAN で始まる
    const url = await startServer(t, [{
      id: "n9", kind: "nam:marshall-jcm800", x: 255, y: 40, port: "", sample: "", bypass: false,
      params: { input_db: 0, output_db: 0 },
    }]);
    const { browser } = await launchResolvedChromium();
    t.after(() => browser.close());
    const page = await browser.newPage({
      viewport: touch ? { width: 390, height: 844 } : { width: 1280, height: 760 },
      hasTouch: touch, isMobile: touch,
    });
    page.setDefaultTimeout(5000);
    const { stroke, tap } = await gestures(page, touch);
    await page.goto(url);
    const amp = page.locator(".pedal-node.is-nam");
    const channel = amp.locator(".amp-channel");
    const close = page.getByRole("button", { name: "パネルを閉じる" });
    const lit = name => channel.locator(".active", { hasText: name }).waitFor();
    await lit("CLEAN");

    await tap(channel);
    await lit("LEAD");
    assert.equal(await close.count(), 0, "チャンネルを押すと面板が開いた");
    assert.equal(await amp.locator("[data-power]").getAttribute("aria-pressed"), "true", "電源が切り替わった");

    // 引けば箱が動き、長押しすれば面板が開く。どちらもチャンネルは替わらない
    const before = await point(amp);
    await stroke(await point(channel), 0, 40);
    assert.ok((await point(amp)).y - before.y > 20, "チャンネルを掴んでも箱が動かない");
    await lit("LEAD");
    await stroke(await point(channel), 0, 0, () => close.waitFor());
    await tap(close);
    await close.waitFor({ state: "hidden" });
    await lit("LEAD");

    // 配置モードでは、押しても替わらない
    const hand = page.getByRole("button", { name: "配置モード" });
    const button = amp.getByRole("button", { name: "に切り替える" });
    await button.waitFor();
    await tap(hand);
    await button.waitFor({ state: "detached" });
    await stroke(await point(channel), 0, 0);
    await tap(hand);
    await button.waitFor();
    await lit("LEAD");

    // 選んだチャンネルは保存され、開き直しても残る
    await page.reload();
    await lit("LEAD");
    await tap(channel);
    await lit("CLEAN");
  });
}

test("破損した settings.json の警告バナーを表示し、閉じると消える", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "vertfx-corrupt-settings-"));
  await writeFile(join(dir, "settings.json"), "{broken json");
  const bin = join(process.env.CARGO_TARGET_DIR ?? "target", "release", "vertfx");
  const server = spawn(bin, ["serve", "--listen", "127.0.0.1:0", "--state-dir", dir], {
    env: { ...process.env, VERTFX_WIFI_FAKE: "client", VERTFX_SYSTEM_FAKE: "1", NO_COLOR: "1" },
    stdio: ["ignore", "pipe", "inherit"],
  });
  t.after(async () => {
    if (server.pid && server.exitCode === null && !server.signalCode) {
      const exited = once(server, "exit");
      server.kill();
      await exited;
    }
    await rm(dir, { recursive: true, force: true });
  });
  await once(server, "spawn");
  const lines = createInterface({ input: server.stdout });
  let url = null;
  const timeout = setTimeout(() => lines.close(), 30000);
  try {
    for await (const line of lines) {
      const m = line.match(/http:\/\/127\.0\.0\.1:\d+\//);
      if (m) {
        url = m[0];
        break;
      }
    }
  } finally {
    clearTimeout(timeout);
    lines.close();
    server.stdout.resume();
  }
  assert.ok(url, "vertfx の待ち受けを確認できなかった");

  const { browser } = await launchResolvedChromium();
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 1280, height: 760 } });
  page.setDefaultTimeout(5000);
  await page.goto(url);

  const alerts = page.locator(".storage-alerts");
  await alerts.getByText("設定ファイルを既定値で起動しました").waitFor();
  await alerts.getByText(/settings\.json\.corrupt-/).waitFor();
  await alerts.getByRole("button", { name: "閉じる" }).click();
  await alerts.waitFor({ state: "detached" });
});

test("save_error バナーを表示し、回復（null）で自動的に消える", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "vertfx-save-err-ui-"));
  const { mkdir, rm: rmPath } = await import("node:fs/promises");
  const libPath = join(dir, "library.json");
  const bin = join(process.env.CARGO_TARGET_DIR ?? "target", "release", "vertfx");
  const server = spawn(bin, ["serve", "--listen", "127.0.0.1:0", "--state-dir", dir], {
    env: { ...process.env, VERTFX_WIFI_FAKE: "client", VERTFX_SYSTEM_FAKE: "1", NO_COLOR: "1" },
    stdio: ["ignore", "pipe", "inherit"],
  });
  t.after(async () => {
    if (server.pid && server.exitCode === null && !server.signalCode) {
      const exited = once(server, "exit");
      server.kill();
      await exited;
    }
    await rm(dir, { recursive: true, force: true });
  });
  await once(server, "spawn");
  const lines = createInterface({ input: server.stdout });
  let url = null;
  const timeout = setTimeout(() => lines.close(), 30000);
  try {
    for await (const line of lines) {
      const m = line.match(/http:\/\/127\.0\.0\.1:\d+\//);
      if (m) {
        url = m[0];
        break;
      }
    }
  } finally {
    clearTimeout(timeout);
    lines.close();
    server.stdout.resume();
  }
  assert.ok(url, "vertfx の待ち受けを確認できなかった");

  const { browser } = await launchResolvedChromium();
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 1280, height: 760 } });
  page.setDefaultTimeout(8000);
  await page.goto(url);
  await page.locator(".react-flow__pane").waitFor();

  // library.json の場所にディレクトリを置いてノード移動で自動保存を失敗させる
  await mkdir(libPath);
  const inputNode = page.locator(".pedal-node").first();
  const box = await inputNode.boundingBox();
  assert.ok(box);
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width / 2 + 40, box.y + box.height / 2 + 20, { steps: 5 });
  await page.mouse.up();

  const alerts = page.locator(".storage-alerts");
  await alerts.getByText("保存できませんでした", { exact: true }).waitFor();

  // 障害を取り除くと次の 1 秒周期の再試行で成功し、バナーが自動で消える
  await rmPath(libPath, { recursive: true });
  await alerts.waitFor({ state: "detached" });
});
