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
  return [
    http.get("/api/system", () => HttpResponse.json(system)),
    http.post("/api/system/settings", async ({ request }) => {
      const patch = (await request.json().catch(() => ({}))) as Partial<SystemState["developer"]>;
      return HttpResponse.json({
        ...system,
        developer: { ...system.developer, ...patch },
      });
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
    http.get("/api/wifi", () => {
      if (wifiErrorStatus) {
        return HttpResponse.json(
          { error: "NetworkManager D-Bus への接続に失敗した" },
          { status: wifiErrorStatus },
        );
      }
      return HttpResponse.json(wifi);
    }),
    http.post("/api/wifi/scan", () => HttpResponse.json(wifi)),
    http.post("/api/wifi/connect", async ({ request }) => {
      const body = (await request.json().catch(() => ({}))) as { ssid?: string };
      return HttpResponse.json({ ok: true, ssid: body.ssid ?? "", switching: true });
    }),
    http.post("/api/wifi/use", () =>
      HttpResponse.json({ ok: true, ssid: wifi.saved[0]?.ssid ?? "", switching: true }),
    ),
    http.delete("/api/wifi/connections/:uuid", () => HttpResponse.json({ ok: true })),
    http.post("/api/wifi/error/dismiss", () => HttpResponse.json({ ok: true })),
    http.get("/api/samples/:id/original", () =>
      new HttpResponse(new Uint8Array(0), {
        status: 200,
        headers: { "Content-Type": "audio/wav" },
      }),
    ),
  ];
}

export const defaultHandlers = createApiHandlers();
