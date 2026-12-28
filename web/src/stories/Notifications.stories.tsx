import { Alert, Button, useToast } from "@nuage/ui";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { useEffect, useRef, useState } from "react";

function ToastShowcase({ variant }: { variant: "both" | "warn" | "accent" }) {
  const toast = useToast();
  const firedRef = useRef(false);

  useEffect(() => {
    if (firedRef.current) return;
    firedRef.current = true;
    if (variant === "warn" || variant === "both") {
      toast("オーディオインターフェースが見つからないため音が出ません", "warn");
    }
    if (variant === "accent" || variant === "both") {
      toast("配線を保存して DSP へ反映しました", "accent");
    }
  }, [toast, variant]);

  return <div style={{ minHeight: "240px", padding: 24 }} />;
}

function StorageAlertShowcase({ kind }: { kind: "save" | "settings" | "both" }) {
  const [settingsOpen, setSettingsOpen] = useState(kind === "settings" || kind === "both");
  return (
    <div className="storage-alerts" style={{ maxWidth: 720 }}>
      {(kind === "save" || kind === "both") && (
        <Alert tone="warn" title="保存できませんでした">
          自動で再試行します。配線を保存できませんでした（/var/lib/vertfx/library.json）
        </Alert>
      )}
      {settingsOpen && (
        <Alert tone="warn" title="設定ファイルを既定値で起動しました">
          <div className="settings-alert-row">
            <span>
              設定ファイル（settings.json）が破損していたため、別名（settings.json.corrupt-1700000000）で保存して既定値で起動しました。
            </span>
            <Button size="sm" variant="ghost" onClick={() => setSettingsOpen(false)}>
              閉じる
            </Button>
          </div>
        </Alert>
      )}
    </div>
  );
}

const meta = {
  title: "周辺画面/通知 (Toast)",
  component: ToastShowcase,
  args: {
    variant: "both",
  },
} satisfies Meta<typeof ToastShowcase>;

export default meta;
type Story = StoryObj<typeof meta>;

export const WarnAndAccent: Story = {
  name: "トースト通知（警告・情報）",
  args: {
    variant: "both",
  },
};

export const SaveErrorAlert: Story = {
  name: "保存失敗バナー（自動再試行）",
  render: () => <StorageAlertShowcase kind="save" />,
};

export const SettingsCorruptAlert: Story = {
  name: "設定破損退避バナー",
  render: () => <StorageAlertShowcase kind="settings" />,
};
