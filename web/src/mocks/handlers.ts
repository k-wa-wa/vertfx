import { http, HttpResponse } from "msw";
import type { SystemState, WifiState } from "../api";
import { SYSTEM_LATEST, WIFI_AP } from "./fixtures";

export function createApiHandlers({
  system = SYSTEM_LATEST,
  wifi = WIFI_AP,
  wifiErrorStatus,
}: {
  system?: SystemState;
  wifi?: WifiState;
  wifiErrorStatus?: number;
} = {}) {
  let disconnectedBeforeAp = false;

  function busyResponse() {
    return HttpResponse.json({ error: "Wi-Fi を切り替え中です" }, { status: 409 });
  }

  function switchTo(ssid: string) {
    if (wifi.switching_to) return busyResponse();
    const saved = wifi.saved.some((s) => s.ssid === ssid)
      ? wifi.saved
      : [...wifi.saved, { name: ssid, ssid, uuid: crypto.randomUUID(), active: false }];
    wifi = { ...wifi, saved, switching_to: ssid, last_error: null };
    setTimeout(() => {
      if (ssid === "WrongNet") {
        disconnectedBeforeAp = wifi.mode === "ap";
        wifi = {
          ...wifi,
          switching_to: null,
          last_error: {
            ssid,
            reason: "認証に失敗しました",
            at: Math.floor(Date.now() / 1000),
            kind: "client",
          },
        };
        return;
      }
      wifi = {
        ...wifi,
        switching_to: null,
        mode: "client",
        manual_ap: false,
        active_ssid: ssid,
        ip: "192.168.10.42",
        ap_ssid: null,
        ap_passphrase: null,
        scan_from_cache: false,
        scan_note: null,
        saved: saved.map((s) => ({ ...s, active: s.ssid === ssid })),
        networks: wifi.networks.map((n) => ({ ...n, in_use: n.ssid === ssid })),
      };
    }, 1600);
    return HttpResponse.json({ ok: true, ssid, switching: true });
  }

  return [
    http.get("/api/system", () => HttpResponse.json(system)),
    http.post("/api/system/settings", async ({ request }) => {
      const patch = (await request.json().catch(() => ({}))) as Partial<SystemState["developer"]>;
      return HttpResponse.json({
        ...system,
        developer: { ...system.developer, ...patch },
      });
    }),
    http.post("/api/system/hostname", async ({ request }) => {
      if (!system.hostname.available) {
        return HttpResponse.json(
          { error: system.hostname.unavailable_reason ?? "この環境ではホスト名を変更できません" },
          { status: 501 },
        );
      }
      const body = (await request.json().catch(() => ({}))) as { hostname?: string };
      const trimmed = (body.hostname ?? "").trim();
      if (!trimmed) {
        return HttpResponse.json({ error: "ホスト名を入力してください" }, { status: 400 });
      }
      if (trimmed.includes(".")) {
        return HttpResponse.json(
          { error: ".local などのドット（.）は付けず、名前だけを入力してください" },
          { status: 400 },
        );
      }
      if (trimmed.length > 63) {
        return HttpResponse.json(
          { error: "ホスト名は 63 文字以内で入力してください" },
          { status: 400 },
        );
      }
      if (trimmed.startsWith("-") || trimmed.endsWith("-")) {
        return HttpResponse.json(
          { error: "先頭と末尾にハイフン（-）は使えません" },
          { status: 400 },
        );
      }
      if (!/^[a-z0-9-]+$/.test(trimmed)) {
        return HttpResponse.json(
          { error: "英小文字（a-z）・数字（0-9）・ハイフン（-）のみ使えます" },
          { status: 400 },
        );
      }
      if (trimmed === "localhost") {
        return HttpResponse.json(
          { error: "localhost はホスト名として指定できません" },
          { status: 400 },
        );
      }
      system = {
        ...system,
        hostname: {
          ...system.hostname,
          configured: trimmed,
          active: trimmed,
          error: null,
        },
      };
      return HttpResponse.json({ ok: true, system });
    }),
    http.post("/api/system/update/check", () => HttpResponse.json(system)),
    http.post("/api/system/update/apply", () =>
      HttpResponse.json({ ok: true, system }),
    ),
    http.post("/api/system/rollback/dismiss", () =>
      HttpResponse.json({
        ok: true,
        system: {
          ...system,
          update: { ...system.update, rollback: null },
        },
      }),
    ),
    http.post("/api/system/settings-error/dismiss", () => {
      system = { ...system, settings_error: null };
      return HttpResponse.json({ ok: true, system });
    }),
    http.post("/api/system/poweroff", () => {
      if (!system.poweroff.available) {
        return HttpResponse.json(
          { error: system.poweroff.unavailable_reason ?? "この環境では電源を切れません" },
          { status: 501 },
        );
      }
      if (system.poweroff.state === "shutting_down") {
        return HttpResponse.json(
          { error: "すでに電源を切っています" },
          { status: 409 },
        );
      }
      system = {
        ...system,
        poweroff: { ...system.poweroff, state: "shutting_down" },
      };
      return HttpResponse.json({ ok: true, system });
    }),
    http.get("/api/wifi", () => {
      if (wifiErrorStatus) {
        return HttpResponse.json(
          { error: "NetworkManager D-Bus への接続に失敗しました" },
          { status: wifiErrorStatus },
        );
      }
      // AP 復帰前の未接続を必ず一度返す。ポーリング間隔に依存させない。
      if (disconnectedBeforeAp) {
        disconnectedBeforeAp = false;
        return HttpResponse.json({
          ...wifi,
          mode: "disconnected",
          ap_ssid: null,
          ap_passphrase: null,
          ip: null,
          scan_from_cache: false,
          scan_note: null,
        });
      }
      return HttpResponse.json(wifi);
    }),
    http.post("/api/wifi/scan", () => HttpResponse.json(wifi)),
    http.post("/api/wifi/ap", () => {
      if (wifi.switching_to) return busyResponse();
      wifi = {
        ...WIFI_AP,
        manual_ap: true,
        active_ssid: null,
        saved: wifi.saved.map((s) => ({ ...s, active: false })),
        networks: wifi.networks.map((n) => ({ ...n, in_use: false })),
      };
      return HttpResponse.json({ ok: true, switching: true });
    }),
    http.delete("/api/wifi/ap", () => {
      if (wifi.switching_to) return busyResponse();
      if (wifi.manual_ap) {
        wifi = {
          ...wifi,
          manual_ap: false,
          ...(wifi.mode === "ap" && {
            mode: "disconnected" as const,
            ap_ssid: null,
            ap_passphrase: null,
            ip: null,
            scan_from_cache: false,
            scan_note: null,
          }),
        };
      }
      return HttpResponse.json({ ok: true });
    }),
    http.post("/api/wifi/connect", async ({ request }) => {
      const { ssid } = (await request.json()) as { ssid: string };
      return switchTo(ssid);
    }),
    http.post("/api/wifi/use", async ({ request }) => {
      const { uuid } = (await request.json()) as { uuid: string };
      const saved = wifi.saved.find((s) => s.uuid === uuid);
      return saved ? switchTo(saved.ssid) : HttpResponse.json({ error: "設定が見つかりません" }, { status: 400 });
    }),
    http.delete("/api/wifi/connections/:uuid", ({ params }) => {
      const removed = wifi.saved.find((s) => s.uuid === params.uuid);
      wifi = {
        ...wifi,
        saved: wifi.saved.filter((s) => s !== removed),
        ...(removed?.active && { mode: "disconnected", active_ssid: null, ip: null }),
      };
      return HttpResponse.json({ ok: true });
    }),
    http.post("/api/wifi/error/dismiss", () => {
      wifi = { ...wifi, last_error: null };
      return HttpResponse.json({ ok: true });
    }),
    http.get("/api/samples/:id/original", () =>
      new HttpResponse(new Uint8Array(0), {
        status: 200,
        headers: { "Content-Type": "audio/wav" },
      }),
    ),
  ];
}

export const defaultHandlers = createApiHandlers();
