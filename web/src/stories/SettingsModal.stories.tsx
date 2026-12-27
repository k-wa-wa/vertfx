import type { Meta, StoryObj } from "@storybook/react-vite";
import { http, HttpResponse } from "msw";
import { useEffect, useState } from "react";
import { expect, userEvent, waitFor, within } from "storybook/test";
import type { Live, SystemState } from "../api";
import type { MidiSignal } from "../MidiSettings";
import { SettingsModal, type SettingsCategory } from "../SettingsModal";
import { BUNDLED_CATALOG } from "../mocks/catalog";
import { applyLiveOp } from "../mocks/live";
import {
  MOCK_LIVE,
  SYSTEM_HOSTNAME_ERROR,
  SYSTEM_HOSTNAME_UNAVAILABLE,
  SYSTEM_LATEST,
  SYSTEM_POWEROFF_UNAVAILABLE,
  SYSTEM_REBOOTING,
  SYSTEM_ROLLBACK_FAILED,
  SYSTEM_RUNNING,
  SYSTEM_SSH_UNAVAILABLE,
  SYSTEM_UPDATE_AVAILABLE,
  WIFI_AP,
  WIFI_CLIENT,
  WIFI_LAST_ERROR,
  WIFI_UNAVAILABLE,
} from "../mocks/fixtures";
import { createApiHandlers } from "../mocks/handlers";

const noop = () => {};

function SettingsHarness({
  bufferSize = 128,
  initialSystem,
  initialCategory,
  wifiHostname = "vertfx.local",
  isKiosk = false,
  failWifiFetch = false,
  initialLive = MOCK_LIVE,
  midiSignal = null,
  failWifiNetwork = false,
  failRollbackDismiss = false,
  failHostnameInvalid = false,
  failHostnameApply = false,
  failHostnameNetwork = false,
}: {
  bufferSize?: number;
  initialSystem: SystemState | null;
  initialCategory?: SettingsCategory;
  wifiHostname?: string;
  isKiosk?: boolean;
  failWifiFetch?: boolean;
  initialLive?: Live;
  midiSignal?: MidiSignal | null;
  failWifiNetwork?: boolean;
  failRollbackDismiss?: boolean;
  failHostnameInvalid?: boolean;
  failHostnameApply?: boolean;
  failHostnameNetwork?: boolean;
}) {
  const [live, setLive] = useState(initialLive);
  const [size, setSize] = useState(bufferSize);
  const [system, setSystem] = useState<SystemState | null>(initialSystem);
  const needsFetchMock =
    failWifiFetch ||
    failWifiNetwork ||
    failRollbackDismiss ||
    failHostnameInvalid ||
    failHostnameApply ||
    failHostnameNetwork;
  const [fetchReady, setFetchReady] = useState(!needsFetchMock);

  useEffect(() => {
    if (!needsFetchMock) return;
    const origFetch = window.fetch.bind(window);
    let currentSystem = initialSystem;
    window.fetch = (input, init) => {
      const url = typeof input === "string" ? input : input instanceof Request ? input.url : String(input);
      if ((failWifiFetch || failWifiNetwork) && url.includes("/api/wifi")) {
        return Promise.reject(
          failWifiNetwork
            ? new TypeError("Failed to fetch")
            : new Error("NetworkManager D-Bus への接続に失敗しました"),
        );
      }
      if (failRollbackDismiss && url.includes("/api/system/rollback/dismiss")) {
        return Promise.resolve(
          new Response("<html>502 Bad Gateway</html>", { status: 502 }),
        );
      }
      if (failHostnameInvalid && url.includes("/api/system/hostname")) {
        return Promise.resolve(
          new Response(
            JSON.stringify({ error: "この名前は使用できません" }),
            { status: 400, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      if (failHostnameApply && url.includes("/api/system/hostname")) {
        currentSystem = SYSTEM_HOSTNAME_ERROR;
        return Promise.resolve(
          new Response(
            JSON.stringify({
              error:
                "10 秒以内にホスト名「vertfx-3」の反映を確認できませんでした。少し待ってからもう一度「変更」を押してください。直らなければ本体を再起動してください",
            }),
            { status: 500, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      if (failHostnameApply && url.endsWith("/api/system") && currentSystem) {
        return Promise.resolve(
          new Response(JSON.stringify(currentSystem), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          }),
        );
      }
      if (
        failHostnameNetwork &&
        url.includes("/api/system/hostname")
      ) {
        return Promise.reject(new TypeError("Failed to fetch"));
      }
      if (
        failHostnameNetwork &&
        url.endsWith("/api/system") &&
        currentSystem
      ) {
        // 初期読み込み後の再取得だけを通信断にするため、1 回目は成功させる
        const res = currentSystem;
        currentSystem = null;
        return Promise.resolve(
          new Response(JSON.stringify(res), {
            status: 200,
            headers: { "Content-Type": "application/json" },
          }),
        );
      }
      if (failHostnameNetwork && url.endsWith("/api/system")) {
        return Promise.reject(new TypeError("Failed to fetch"));
      }
      return origFetch(input, init);
    };
    setFetchReady(true);
    return () => {
      window.fetch = origFetch;
    };
  }, [
    needsFetchMock,
    failWifiFetch,
    failWifiNetwork,
    failRollbackDismiss,
    failHostnameInvalid,
    failHostnameApply,
    failHostnameNetwork,
    initialSystem,
  ]);

  if (!fetchReady) return null;

  return (
    <SettingsModal
      bufferSize={size}
      live={live}
      catalog={BUNDLED_CATALOG}
      midiSignal={midiSignal}
      onLiveOp={(op) => setLive((prev) => applyLiveOp(prev, op))}
      system={system}
      initialCategory={initialCategory}
      wifiHostname={wifiHostname}
      isKiosk={isKiosk}
      onChangeBufferSize={setSize}
      onSystemChange={setSystem}
      onClose={noop}
    />
  );
}

const meta = {
  title: "周辺画面/設定 (SettingsModal)",
  component: SettingsHarness,
  args: {
    bufferSize: 128,
    initialSystem: SYSTEM_LATEST,
  },
} satisfies Meta<typeof SettingsHarness>;

export default meta;
type Story = StoryObj<typeof meta>;

export const Top: Story = {
  name: "設定トップ（スマホでカテゴリ一覧）",
  args: {
    initialCategory: undefined,
  },
};

export const Audio: Story = {
  name: "オーディオ（バッファサイズ選択）",
  args: {
    initialCategory: "audio",
    bufferSize: 128,
  },
};

export const Midi: Story = {
  name: "MIDI（機器・スイッチの一覧）",
  args: {
    initialCategory: "midi",
    midiSignal: { trigger: { kind: "cc", number: 21 }, value: 127 },
  },
  play: async () => {
    const screen = within(document.body);
    // スイッチは一覧の行で、割り当てを短く添える
    const sw1 = await screen.findByRole("button", { name: /^スイッチ 1/ });
    await expect(sw1).toHaveTextContent("前のシーン · 長押し 前のパッチ");
    await expect(sw1).toHaveTextContent("CC 20");
    await expect(screen.getByText("CC 21 · 127")).toBeInTheDocument();
  },
};

/** スイッチを押すと短押し・長押しを選ぶ画面が開き、選ぶと一覧にも出る */
export const MidiEditSwitch: Story = {
  name: "MIDI / スイッチを開いて割り当てを変える",
  args: {
    initialCategory: "midi",
  },
  play: async () => {
    const screen = within(document.body);
    await userEvent.click(await screen.findByRole("button", { name: /^スイッチ 3/ }));
    const dialog = await screen.findByRole("dialog", { name: "スイッチ 3 · 全パッチ共通" });
    await userEvent.selectOptions(within(dialog).getByLabelText("長押し"), "前のパッチ");
    await userEvent.click(within(dialog).getByRole("button", { name: "完了" }));
    await waitFor(() =>
      expect(screen.getByRole("button", { name: /^スイッチ 3/ })).toHaveTextContent("長押し 前のパッチ"),
    );
  },
};

export const MidiPatchOverride: Story = {
  name: "MIDI / 今のパッチだけ上書き（シーン・機材を選べる）",
  args: {
    initialCategory: "midi",
  },
  play: async () => {
    const screen = within(document.body);
    await userEvent.click(await screen.findByRole("tab", { name: "歪み（直列）" }));
    // 短押しは共通のまま（薄く出す）、長押しはこのパッチだけソロへ
    const sw3 = screen.getByRole("button", { name: /^スイッチ 3/ });
    await expect(sw3).toHaveTextContent("ブースト（+3 dB） · 長押し ソロ");
    await expect(within(sw3).getByText("ブースト（+3 dB）")).toHaveClass("midi-inherited");
    await expect(within(sw3).getByText("長押し ソロ")).toHaveClass("midi-own");
    await userEvent.click(screen.getByRole("button", { name: /^スイッチ 4/ }));
    const dialog = await screen.findByRole("dialog", { name: "スイッチ 4 · 歪み（直列）" });
    // 共通の割り当て（タップテンポ）を引き継いでいる間は、値を薄く出す
    await expect(within(dialog).getByLabelText("短押し")).toHaveDisplayValue("タップテンポ");
    await expect(within(dialog).getByLabelText("短押し").closest(".nui-field")).toHaveClass("midi-inherited");
    await userEvent.selectOptions(within(dialog).getByLabelText("短押し"), "TS808");
    await expect(within(dialog).getByLabelText("短押し")).toHaveDisplayValue("TS808");
    await expect(within(dialog).getByLabelText("短押し").closest(".nui-field")).not.toHaveClass("midi-inherited");
  },
};

/** 削除は、開いた画面のごみ箱から確かめてから行う */
export const MidiRemoveSwitch: Story = {
  name: "MIDI / スイッチを確かめてから削除する",
  args: {
    initialCategory: "midi",
  },
  play: async () => {
    const screen = within(document.body);
    await userEvent.click(await screen.findByRole("button", { name: /^スイッチ 4/ }));
    const dialog = await screen.findByRole("dialog", { name: "スイッチ 4 · 全パッチ共通" });
    await userEvent.click(within(dialog).getByRole("button", { name: "スイッチ 4 を削除" }));
    await waitFor(() =>
      expect(within(dialog).getByText("「スイッチ 4」を削除しますか？")).toBeVisible(),
    );
    await userEvent.click(within(dialog).getByRole("button", { name: "削除" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: /^スイッチ 4/ })).toBeNull());
  },
};

export const MidiLearning: Story = {
  name: "MIDI / スイッチの追加を待っている・機器なし",
  args: {
    initialCategory: "midi",
    initialLive: {
      ...MOCK_LIVE,
      learning: true,
      midi: { unavailable_reason: null, devices: [] },
      switches: MOCK_LIVE.switches.map((w, i) => (i === 3 ? { ...w, trigger: { kind: "pc", number: 5 }, releases: false } : w)),
    },
  },
  play: async () => {
    const screen = within(document.body);
    await expect(await screen.findByRole("button", { name: /踏んでください…/ })).toBeDisabled();
    await userEvent.click(screen.getByRole("button", { name: "キャンセル" }));
    await expect(await screen.findByRole("button", { name: "スイッチを追加" })).toBeEnabled();
  },
};

export const MidiUnavailable: Story = {
  name: "MIDI / ALSA の MIDI を開けない",
  args: {
    initialCategory: "midi",
    initialLive: {
      ...MOCK_LIVE,
      midi: { unavailable_reason: "ALSA のシーケンサーを開けません: No such file or directory", devices: [] },
    },
  },
};

export const WifiAp: Story = {
  name: "Wi-Fi / AP 接続用 QR コード",
  args: {
    initialCategory: "wifi",
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_AP }),
    },
  },
};

export const WifiClient: Story = {
  name: "Wi-Fi / 接続先あり（保存済み一覧）",
  args: {
    initialCategory: "wifi",
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_CLIENT }),
    },
  },
};

export const WifiCaptive: Story = {
  name: "Wi-Fi / キャプティブポータル起動",
  args: {
    initialCategory: "wifi",
    wifiHostname: "192.168.4.1",
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_AP }),
    },
  },
  play: async () => {
    const screen = within(document.body);
    await userEvent.selectOptions(await screen.findByLabelText("Wi-Fi モード"), "client");
    await userEvent.click(await screen.findByText("HomeStudio-5G"));
    await waitFor(() => expect(screen.getByText(/この端末も同じ Wi-Fi/)).toBeVisible());
  },
};

export const WifiApHostname: Story = {
  ...WifiCaptive,
  name: "Wi-Fi / vertfx.local からの接続案内",
  args: { initialCategory: "wifi", wifiHostname: "vertfx.local" },
};

export const WifiBackToQr: Story = {
  name: "Wi-Fi / 一覧から AP の QR に戻る",
  args: { initialCategory: "wifi" },
  parameters: { msw: { handlers: createApiHandlers({ wifi: WIFI_AP }) } },
  play: async () => {
    const screen = within(document.body);
    const mode = await screen.findByLabelText("Wi-Fi モード");
    await userEvent.selectOptions(mode, "client");
    await userEvent.selectOptions(mode, "ap");
    await expect(await screen.findByText("vertfx-ABCD")).toBeVisible();
    await expect(screen.queryByText("キャンセル")).toBeNull();
  },
};

export const WifiKiosk: Story = {
  name: "Wi-Fi / 本体から接続",
  args: { initialCategory: "wifi", isKiosk: true },
  parameters: { msw: { handlers: createApiHandlers({ wifi: WIFI_AP }) } },
  play: async () => {
    const screen = within(document.body);
    await userEvent.selectOptions(await screen.findByLabelText("Wi-Fi モード"), "client");
    await userEvent.click(await screen.findByText("Atelier-Guest"));
    await waitFor(() => expect(screen.getByLabelText("パスワード")).toBeVisible());
    await expect(screen.queryByText(/この端末も同じ Wi-Fi/)).toBeNull();
  },
};

export const WifiKioskRetryAfterDisconnect: Story = {
  name: "Wi-Fi / 本体で接続失敗後に AP に戻り再入力",
  args: { initialCategory: "wifi", isKiosk: true },
  parameters: {
    msw: {
      handlers: createApiHandlers({
        wifi: {
          ...WIFI_AP,
          networks: [
            ...WIFI_AP.networks,
            { ssid: "WrongNet", signal: 70, security: "WPA2", in_use: false },
          ],
          saved: [
            ...WIFI_AP.saved,
            { uuid: "uuid-wrong", name: "WrongNet", ssid: "WrongNet", active: false },
          ],
        },
      }),
    },
  },
  play: async () => {
    const screen = within(document.body);
    const mode = await screen.findByLabelText("Wi-Fi モード");
    await userEvent.selectOptions(mode, "client");
    await userEvent.click(await screen.findByText("WrongNet"));
    await expect(await screen.findByText("認証に失敗しました", {}, { timeout: 5000 })).toBeVisible();
    // 未接続時には消える AP の注記が、次のポーリングで一覧に戻ることを確かめる。
    const note = /AP 動作中のため、AP 開始前に取得した一覧を表示しています/;
    await expect(screen.queryByText(note)).toBeNull();
    await expect(await screen.findByText(note, {}, { timeout: 10000 })).toBeVisible();
    await expect(mode).toHaveValue("client");
    await expect(screen.getByText("認証に失敗しました")).toBeVisible();
    await userEvent.click(screen.getByText("WrongNet"));
    await expect(await screen.findByLabelText("パスワード")).toBeEnabled();
  },
};

export const WifiManualApFailed: Story = {
  name: "Wi-Fi / 手動 AP の起動失敗と解除",
  args: { initialCategory: "wifi", isKiosk: true },
  parameters: {
    msw: {
      handlers: createApiHandlers({
        wifi: {
          ...WIFI_AP,
          mode: "disconnected",
          manual_ap: true,
          ap_ssid: null,
          ap_passphrase: null,
          ip: null,
          scan_from_cache: false,
          scan_note: null,
          last_error: {
            ssid: "vertfx-ABCD",
            reason: "nmcli を実行できませんでした",
            at: 1,
            kind: "ap",
          },
        },
      }),
    },
  },
  play: async () => {
    const screen = within(document.body);
    await waitFor(() => expect(screen.getByText("AP を起動できませんでした")).toBeVisible());
    await expect(screen.queryByText(/に接続できませんでした/)).toBeNull();
    await expect(screen.getByText("nmcli を実行できませんでした")).toBeVisible();
    await userEvent.click(await screen.findByRole("button", { name: "AP モードを解除" }));
    await waitFor(() => expect(screen.queryByText("AP モードを解除")).toBeNull());
    await expect(screen.getByText("AP を起動できませんでした")).toBeVisible();
    await expect(screen.getByLabelText("Wi-Fi モード")).toBeEnabled();
  },
};

export const WifiClientAndApFailed: Story = {
  name: "Wi-Fi / 接続失敗と AP 起動失敗の連結",
  args: { initialCategory: "wifi", isKiosk: true },
  parameters: {
    msw: {
      handlers: createApiHandlers({
        wifi: {
          ...WIFI_AP,
          mode: "disconnected",
          manual_ap: true,
          ap_ssid: null,
          ap_passphrase: null,
          ip: null,
          scan_from_cache: false,
          scan_note: null,
          last_error: {
            ssid: "HomeStudio-5G",
            reason:
              "パスワードが合っていない可能性があります（認証に失敗しました）。AP を起動できませんでした: Connection activation failed",
            at: 1,
            kind: "client",
          },
        },
      }),
    },
  },
  play: async () => {
    const screen = within(document.body);
    await waitFor(() =>
      expect(screen.getByText("「HomeStudio-5G」に接続できませんでした")).toBeVisible(),
    );
    await expect(
      screen.getByText(/AP を起動できませんでした: Connection activation failed/),
    ).toBeVisible();
  },
};

export const WifiApCancelledWhileStarting: Story = {
  name: "Wi-Fi / 起動待ちに別の端末が手動 AP を解除",
  args: { initialCategory: "wifi", isKiosk: true },
  parameters: {
    msw: {
      handlers: [
        // 依頼は受け付けるが、次の状態取得までに指定が解除されている。
        http.post("/api/wifi/ap", () => HttpResponse.json({ ok: true, switching: true })),
        ...createApiHandlers({ wifi: WIFI_CLIENT }),
      ],
    },
  },
  play: async () => {
    const screen = within(document.body);
    const mode = await screen.findByLabelText("Wi-Fi モード");
    await userEvent.selectOptions(mode, "ap");
    await userEvent.click(await screen.findByRole("button", { name: "切り替える" }));
    await expect(await screen.findByText("AP を起動中…")).toBeVisible();
    await waitFor(() => expect(mode).toBeEnabled(), { timeout: 5000 });
    await expect(mode).toHaveValue("client");
    await expect(screen.queryByText("AP を起動中…")).toBeNull();
  },
};

export const WifiSwitching: Story = {
  name: "Wi-Fi / 接続処理中",
  args: { initialCategory: "wifi" },
  parameters: {
    msw: { handlers: createApiHandlers({ wifi: { ...WIFI_CLIENT, switching_to: "Studio-5G" } }) },
  },
};

export const WifiPassword: Story = {
  name: "Wi-Fi / パスワード入力",
  args: { initialCategory: "wifi" },
  parameters: { msw: { handlers: createApiHandlers({ wifi: WIFI_CLIENT }) } },
  play: async () => {
    const screen = within(document.body);
    await userEvent.click(await screen.findByText("Atelier-Guest"));
    await waitFor(() => expect(screen.getByLabelText("パスワード")).toBeVisible());
  },
};

export const WifiRetryPassword: Story = {
  name: "Wi-Fi / 保存後のパスワード再入力",
  args: { initialCategory: "wifi" },
  parameters: {
    msw: {
      handlers: createApiHandlers({
        wifi: { ...WIFI_CLIENT, last_error: { ssid: "Studio-5G", reason: "認証に失敗しました", at: 1 } },
      }),
    },
  },
  play: async () => {
    const screen = within(document.body);
    await userEvent.click(await screen.findByText("Studio-5G"));
    await waitFor(() => expect(screen.getByLabelText("パスワード")).toBeVisible());
  },
};

export const WifiEdit: Story = {
  name: "Wi-Fi / 圏外の設定を編集",
  args: { initialCategory: "wifi" },
  parameters: { msw: { handlers: createApiHandlers({ wifi: WIFI_CLIENT }) } },
  play: async () => {
    const screen = within(document.body);
    await userEvent.click(await screen.findByText("編集"));
    await waitFor(() => expect(screen.getByText("圏外")).toBeVisible());
    await expect(screen.getByRole("button", { name: "接続" })).toBeVisible();
  },
};

export const WifiConfirmAp: Story = {
  name: "Wi-Fi / AP への切り替え確認",
  args: { initialCategory: "wifi" },
  parameters: { msw: { handlers: createApiHandlers({ wifi: WIFI_CLIENT }) } },
  play: async () => {
    const screen = within(document.body);
    await userEvent.selectOptions(await screen.findByLabelText("Wi-Fi モード"), "ap");
    await waitFor(() => expect(screen.getByText("キャンセル")).toBeVisible());
    await expect(screen.getByText(/vertfx-XXXX/)).toBeVisible();
  },
};

export const WifiUnavailable: Story = {
  name: "Wi-Fi / 利用不可",
  args: {
    initialCategory: "wifi",
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_UNAVAILABLE }),
    },
  },
};

export const WifiLastError: Story = {
  name: "Wi-Fi / 前回の接続失敗",
  args: {
    initialCategory: "wifi",
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_LAST_ERROR }),
    },
  },
};

export const WifiFetchError: Story = {
  name: "Wi-Fi / 取得エラー",
  args: {
    initialCategory: "wifi",
    failWifiFetch: true,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_AP }),
    },
  },
};

export const WifiNetworkError: Story = {
  name: "Wi-Fi / 通信断エラー（TypeError）",
  args: {
    initialCategory: "wifi",
    failWifiNetwork: true,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_AP }),
    },
  },
  play: async () => {
    const body = within(document.body);
    await waitFor(() =>
      expect(
        body.getByText(/Wi-Fi の状態を取得できません: 本体と通信できません（Failed to fetch）/),
      ).toBeVisible(),
    );
  },
};

export const UpdateLatest: Story = {
  name: "アップデート / 最新",
  args: {
    initialCategory: "update",
    initialSystem: SYSTEM_LATEST,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_AP }),
    },
  },
  play: async () => {
    const body = within(document.body);
    const title = await body.findByText("vertfx");
    const row = title.closest(".nui-list-item");
    await expect(row).not.toBeNull();
    await expect(row?.textContent).toContain("a1b2c3d4 (master)");
    const sidebarMatches = await body.findAllByText("a1b2c3d4 (master)");
    await expect(sidebarMatches.length).toBeGreaterThanOrEqual(1);
  },
};

export const UpdateAvailable: Story = {
  name: "アップデート / 更新あり",
  args: {
    initialCategory: "update",
    initialSystem: SYSTEM_UPDATE_AVAILABLE,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_UPDATE_AVAILABLE, wifi: WIFI_AP }),
    },
  },
};

/** 一覧のバージョンを開く。画面を開いた直後は最新版の確認が走り、終わるまで一覧を押せない */
async function openVersion(name: RegExp) {
  const version = await within(document.body).findByRole("button", { name });
  await waitFor(() => expect(version).toBeEnabled());
  await userEvent.click(version);
}

export const UpdatePreview: Story = {
  ...UpdateAvailable,
  name: "アップデート / PR の詳細",
  play: async () => {
    const body = within(document.body);
    await openVersion(/PR #24/);
    const dialog = within(await body.findByRole("dialog", { name: "バージョンの詳細" }));
    await dialog.findByText("UI 刷新");
  },
};

export const UpdateRunning: Story = {
  name: "アップデート / 更新実行中",
  args: {
    initialCategory: "update",
    initialSystem: SYSTEM_RUNNING,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_RUNNING, wifi: WIFI_AP }),
    },
  },
};

export const UpdateRebooting: Story = {
  name: "アップデート / 再起動待ち",
  args: {
    initialCategory: "update",
    initialSystem: SYSTEM_REBOOTING,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_REBOOTING, wifi: WIFI_AP }),
    },
  },
};

export const UpdateRollbackFailed: Story = {
  name: "アップデート / ロールバック通知・失敗",
  args: {
    initialCategory: "update",
    initialSystem: SYSTEM_ROLLBACK_FAILED,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_ROLLBACK_FAILED, wifi: WIFI_AP }),
    },
  },
};

export const UpdateRollbackDismissError: Story = {
  name: "ソフトウェア更新 / 通知を閉じられない（非 JSON 502）",
  args: {
    initialCategory: "update",
    initialSystem: SYSTEM_ROLLBACK_FAILED,
    failRollbackDismiss: true,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_ROLLBACK_FAILED, wifi: WIFI_AP }),
    },
  },
  play: async () => {
    const body = within(document.body);
    const rollbackTitle = await body.findByText("前のバージョンに戻しました");
    const alert = rollbackTitle.closest('[role="alert"], .nui-alert') as HTMLElement | null;
    await expect(alert).not.toBeNull();
    const dismiss = await within(alert!).findByRole("button", { name: "閉じる" });
    await waitFor(() => {
      expect(dismiss).toBeVisible();
      expect(dismiss).toBeEnabled();
    });
    await userEvent.click(dismiss);
    await waitFor(() =>
      expect(body.getByText("サーバーがエラーを返しました（HTTP 502）")).toBeVisible(),
    );
  },
};

export const UpdateConfirmModal: Story = {
  name: "アップデート / 更新確認モーダル",
  args: {
    initialCategory: "update",
    initialSystem: SYSTEM_UPDATE_AVAILABLE,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_UPDATE_AVAILABLE, wifi: WIFI_AP }),
    },
  },
  play: async () => {
    const body = within(document.body);
    await openVersion(/master/);
    await body.findByText("インストールして再起動");
  },
};

async function checkScreenExamples({ args }: { args: { isKiosk?: boolean } }) {
  const body = within(document.body);
  await body.findByText("SSH を許可");
  if (args.isKiosk) {
    await expect(body.queryByText("画面の見本")).toBeNull();
  }
  for (const name of ["Storybook", "画面ギャラリー"]) {
    if (args.isKiosk) {
      await expect(body.queryByRole("link", { name })).toBeNull();
      continue;
    }
    const link = await body.findByRole("link", { name });
    await expect(link).toHaveAttribute("target", "_blank");
    await expect(link).toHaveAttribute("rel", "noopener noreferrer");
  }
}

export const DeveloperNormal: Story = {
  play: checkScreenExamples,
  name: "開発者設定 / 通常（SSH 有効）",
  args: {
    initialCategory: "developer",
    isKiosk: false,
    initialSystem: SYSTEM_LATEST,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_AP }),
    },
  },
};

export const DeveloperSshUnavailable: Story = {
  play: checkScreenExamples,
  name: "開発者設定 / SSH 利用不可",
  args: {
    initialCategory: "developer",
    isKiosk: false,
    initialSystem: SYSTEM_SSH_UNAVAILABLE,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_SSH_UNAVAILABLE, wifi: WIFI_AP }),
    },
  },
};

/** 試用: 足元スイッチ（試用）のオン・オフと、見本の追加・確認してから消す */
export const DeveloperTrial: Story = {
  name: "開発者設定 / 試用（足元スイッチと見本）",
  args: {
    initialCategory: "developer",
    initialSystem: SYSTEM_LATEST,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_AP }),
    },
  },
  play: async () => {
    // 広い画面では設定がモーダルとして body に開く
    const canvas = within(document.body);
    const toggle = await canvas.findByRole("switch", { name: "足元スイッチ（試用）" });
    await expect(toggle).not.toBeChecked();
    await userEvent.click(toggle);
    await waitFor(() => expect(toggle).toBeChecked());

    const row = () => canvas.getByText("見本のパッチとセットリスト").closest(".nui-list-item") as HTMLElement;
    await userEvent.click(within(row()).getByRole("button", { name: "追加" }));
    await userEvent.click(within(row()).getByRole("button", { name: "削除" }));
    const body = within(document.body);
    const confirm = await body.findByRole("dialog", { name: "見本を削除しますか？" });
    await userEvent.click(within(confirm).getByRole("button", { name: "削除" }));
    await waitFor(() => expect(within(row()).getByRole("button", { name: "追加" })).toBeVisible());
  },
};

export const DeveloperKiosk: Story = {
  play: checkScreenExamples,
  name: "開発者設定 / kiosk（画面の見本なし）",
  args: {
    initialCategory: "developer",
    isKiosk: true,
  },
};

export const PoweroffConfirmAvailable: Story = {
  name: "電源を切る / 確認ダイアログ（利用可）",
  args: {
    initialCategory: undefined,
    initialSystem: SYSTEM_LATEST,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_AP }),
    },
  },
  play: async () => {
    const body = within(document.body);
    const item = await body.findByRole("button", { name: "電源を切る" });
    await userEvent.click(item);
    const dialog = within(await body.findByRole("dialog", { name: "電源を切りますか？" }));
    await waitFor(() => {
      expect(dialog.getByRole("button", { name: "キャンセル" })).toBeVisible();
      expect(dialog.getByRole("button", { name: "電源を切る" })).toBeEnabled();
    });
  },
};

export const PoweroffConfirmUnavailable: Story = {
  name: "電源を切る / 確認ダイアログ（利用不可）",
  args: {
    initialCategory: undefined,
    initialSystem: SYSTEM_POWEROFF_UNAVAILABLE,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_POWEROFF_UNAVAILABLE, wifi: WIFI_AP }),
    },
  },
  play: async () => {
    const body = within(document.body);
    const item = await body.findByRole("button", { name: /電源を切る/ });
    await userEvent.click(item);
    const dialog = within(await body.findByRole("dialog", { name: "電源を切りますか？" }));
    await waitFor(() => {
      expect(
        dialog.getByText(/Raspberry Pi 5 実機環境でのみ電源を切れます/),
      ).toBeVisible();
      expect(dialog.getByRole("button", { name: "電源を切る" })).toBeDisabled();
    });
  },
};

export const HostnameDefault: Story = {
  name: "ホスト名 / 初期表示",
  args: {
    initialCategory: "hostname",
    initialSystem: SYSTEM_LATEST,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_CLIENT }),
    },
  },
};

export const HostnameChangeAndWifiUrl: Story = {
  name: "ホスト名 / 変更して Wi-Fi 案内 URL に反映",
  args: {
    initialCategory: "hostname",
    initialSystem: SYSTEM_LATEST,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_CLIENT }),
    },
  },
  play: async () => {
    const body = within(document.body);
    const input = await body.findByLabelText("ホスト名");
    await waitFor(() => expect(input).toBeVisible());
    await expect(input).toHaveValue("vertfx");

    // 制約の事前説明が出ないこと、固定の .local が入力欄の後ろにあること
    await expect(body.queryByText(/英小文字（a-z）/)).toBeNull();
    await expect(body.queryByText(/現在の名前/)).toBeNull();
    await expect(body.getByText(".local", { selector: ".hostname-suffix" })).toBeVisible();

    // .local 付きで入力しても .local が取り除かれる
    const submitBtn = body.getByRole("button", { name: "変更" });
    const inputGroup = input.closest(".hostname-input-group") as HTMLElement;
    await expect(
      Math.abs(inputGroup.getBoundingClientRect().height - submitBtn.getBoundingClientRect().height),
    ).toBeLessThanOrEqual(1);
    const inputTopBefore = inputGroup.getBoundingClientRect().top;

    await userEvent.click(input);
    await waitFor(() => expect(input).toHaveFocus());
    await userEvent.clear(input);
    await expect(input).toHaveValue("");
    await userEvent.type(input, "vertfx-1.local");
    await expect(input).toHaveValue("vertfx-1.local");
    await userEvent.click(submitBtn);
    await waitFor(() => {
      expect(input).toHaveValue("vertfx-1");
      expect(body.getByText("ホスト名を変更しました")).toBeVisible();
      expect(body.getByRole("link", { name: "http://vertfx-1.local:8787" })).toBeVisible();
    });
    // 保存通知はトーストで出るため、入力欄が下へずれない
    await expect(Math.abs(inputGroup.getBoundingClientRect().top - inputTopBefore)).toBeLessThanOrEqual(1);
    // 短時間に続けて保存しても同じトーストが積み重ならない
    await userEvent.clear(input);
    await userEvent.type(input, "vertfx-2");
    await userEvent.click(submitBtn);
    await waitFor(() => {
      expect(body.getByRole("link", { name: "http://vertfx-2.local:8787" })).toBeVisible();
    });
    await expect(body.getAllByText("ホスト名を変更しました")).toHaveLength(1);

    // 狭い画面幅（mobile / kiosk）では詳細画面だけが出るため、先に一覧へ戻る
    const back = body.queryByRole("button", { name: "戻る" });
    if (back) {
      await userEvent.click(back);
    }

    // Wi-Fi 画面の接続先 URL も新しいホスト名に変わる
    await userEvent.click(await body.findByRole("button", { name: /Wi-Fi/ }));
    await userEvent.click(await body.findByRole("button", { name: /HomeStudio-5G の詳細/ }));
    await waitFor(() =>
      expect(body.getByRole("link", { name: "http://vertfx-2.local:8787" })).toBeVisible(),
    );
  },
};

export const HostnameInvalidError: Story = {
  name: "ホスト名 / 不正な名前のエラー",
  args: {
    initialCategory: "hostname",
    initialSystem: SYSTEM_LATEST,
    failHostnameInvalid: true,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_CLIENT }),
    },
  },
  play: async () => {
    const body = within(document.body);
    const input = await body.findByLabelText("ホスト名");
    await waitFor(() => expect(input).toBeVisible());

    // 初期状態ではエラーも制約説明も出ない
    await expect(body.queryByText(/英小文字（a-z）/)).toBeNull();
    await expect(body.queryByRole("alert")).toBeNull();

    // 不正な入力をすると「変更」を押す前に欄のエラーとして表示される（空欄では出さない）
    await userEvent.click(input);
    await waitFor(() => expect(input).toHaveFocus());
    await userEvent.clear(input);
    await expect(input).toHaveValue("");
    await expect(body.queryByRole("alert")).toBeNull();
    await userEvent.type(input, " ");
    await waitFor(() => {
      expect(input).toHaveAttribute("aria-invalid", "true");
      expect(body.getByRole("alert")).toHaveTextContent("英小文字（a-z）・数字（0-9）・ハイフン（-）のみ使えます");
    });
    await userEvent.clear(input);
    await expect(body.queryByRole("alert")).toBeNull();
    await userEvent.type(input, "foo.localhost");
    await waitFor(() => {
      expect(input).toHaveValue("foo.localhost");
      expect(input).toHaveAttribute("aria-invalid", "true");
      expect(body.getByRole("alert")).toHaveTextContent("ドット（.）は使えません");
    });

    await userEvent.clear(input);
    await expect(body.queryByRole("alert")).toBeNull();
    await userEvent.type(input, "vertfx.example");
    await waitFor(() => {
      expect(input).toHaveAttribute("aria-invalid", "true");
      expect(body.getByRole("alert")).toHaveTextContent("ドット（.）は使えません");
    });

    // サーバーからの 400 も欄のエラーとして表示される
    await userEvent.clear(input);
    await userEvent.type(input, "vertfx-bad");
    await waitFor(() => expect(body.queryByRole("alert")).toBeNull());
    await userEvent.click(body.getByRole("button", { name: "変更" }));
    await waitFor(() => {
      expect(input).toHaveAttribute("aria-invalid", "true");
      expect(body.getByRole("alert")).toHaveTextContent("この名前は使用できません");
    });
  },
};

export const HostnameApplyServerError: Story = {
  name: "ホスト名 / 適用失敗（500・別文言）で再取得して 1 つだけ表示",
  args: {
    initialCategory: "hostname",
    initialSystem: SYSTEM_LATEST,
    failHostnameApply: true,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_CLIENT }),
    },
  },
  play: async () => {
    const body = within(document.body);
    const input = await body.findByLabelText("ホスト名");
    await waitFor(() => expect(input).toBeVisible());
    await userEvent.click(input);
    await waitFor(() => expect(input).toHaveFocus());
    await userEvent.clear(input);
    await expect(input).toHaveValue("");
    await userEvent.type(input, "vertfx-3");
    await userEvent.click(body.getByRole("button", { name: "変更" }));
    await waitFor(() => {
      expect(body.getByText("ホスト名を反映できませんでした")).toBeVisible();
      // 再取得した hostname.error と別文言の 500 でも、重複する警告を残さない
      expect(body.queryByText(/10 秒以内/)).toBeNull();
      // 同じ名前の繰り返し（設定値 / 現在有効）も出さない
      expect(body.queryByText(/設定値:/)).toBeNull();
      expect(document.querySelectorAll(".nui-alert")).toHaveLength(1);
    });
  },
};

export const HostnameNetworkError: Story = {
  name: "ホスト名 / 通信断で警告 1 つだけ表示",
  args: {
    initialCategory: "hostname",
    initialSystem: SYSTEM_LATEST,
    failHostnameNetwork: true,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_LATEST, wifi: WIFI_CLIENT }),
    },
  },
  play: async () => {
    const body = within(document.body);
    const input = await body.findByLabelText("ホスト名");
    await waitFor(() => expect(input).toBeVisible());
    await userEvent.click(input);
    await waitFor(() => expect(input).toHaveFocus());
    await userEvent.clear(input);
    await expect(input).toHaveValue("");
    await userEvent.type(input, "vertfx-4");
    await userEvent.click(body.getByRole("button", { name: "変更" }));
    await waitFor(() => {
      const alerts = document.querySelectorAll(".nui-alert");
      expect(alerts).toHaveLength(1);
      expect(alerts[0]).toHaveTextContent(/システムの状態を取得できません/);
      expect(alerts[0]).toHaveTextContent(/Failed to fetch/);
    });
  },
};

const LONG_HOSTNAME = `vertfx-${"a".repeat(56)}`;
const SYSTEM_HOSTNAME_LONG: SystemState = {
  ...SYSTEM_LATEST,
  hostname: {
    available: true,
    unavailable_reason: null,
    configured: LONG_HOSTNAME,
    active: LONG_HOSTNAME,
    error: null,
  },
};

export const HostnameLong: Story = {
  name: "ホスト名 / 63 文字の長い名前",
  args: {
    initialCategory: "hostname",
    initialSystem: SYSTEM_HOSTNAME_LONG,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_HOSTNAME_LONG, wifi: WIFI_CLIENT }),
    },
  },
  play: async () => {
    const body = within(document.body);
    const expectedUrl = `http://${LONG_HOSTNAME}.local:8787`;
    const link = await body.findByRole("link", { name: expectedUrl });
    await waitFor(() => expect(link).toBeVisible());
    const urlLabel = body.getByText("URL");
    const row = link.closest(".nui-list-item") as HTMLElement;
    expect(urlLabel.getBoundingClientRect().width).toBeGreaterThan(20);
    expect(link.getBoundingClientRect().right).toBeLessThanOrEqual(
      row.getBoundingClientRect().right + 1,
    );
    expect(document.documentElement.scrollWidth).toBeLessThanOrEqual(window.innerWidth);

    // 狭い画面幅では一覧へ戻り、Wi-Fi 詳細の URL 行でも見出しが消えず切れないことを確認する
    const back = body.queryByRole("button", { name: "戻る" });
    if (back) {
      await userEvent.click(back);
    }
    await userEvent.click(await body.findByRole("button", { name: /Wi-Fi/ }));
    await userEvent.click(await body.findByRole("button", { name: /HomeStudio-5G の詳細/ }));
    const wifiLink = await body.findByRole("link", { name: expectedUrl });
    await waitFor(() => expect(wifiLink).toBeVisible());
    const wifiUrlRow = wifiLink.closest(".nui-list-item") as HTMLElement;
    const wifiUrlLabel = within(wifiUrlRow).getByText("URL");
    expect(wifiUrlLabel.getBoundingClientRect().width).toBeGreaterThan(20);
    expect(wifiLink.getBoundingClientRect().right).toBeLessThanOrEqual(
      wifiUrlRow.getBoundingClientRect().right + 1,
    );
  },
};

export const HostnameError: Story = {
  name: "ホスト名 / 反映エラー",
  args: {
    initialCategory: "hostname",
    initialSystem: SYSTEM_HOSTNAME_ERROR,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_HOSTNAME_ERROR, wifi: WIFI_CLIENT }),
    },
  },
};

export const HostnameUnavailable: Story = {
  name: "ホスト名 / 非対応環境",
  args: {
    initialCategory: "hostname",
    initialSystem: SYSTEM_HOSTNAME_UNAVAILABLE,
  },
  parameters: {
    msw: {
      handlers: createApiHandlers({ system: SYSTEM_HOSTNAME_UNAVAILABLE, wifi: WIFI_CLIENT }),
    },
  },
};
