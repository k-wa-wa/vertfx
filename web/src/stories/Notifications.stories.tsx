import { useToast } from "@nuage/ui";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { useEffect, useRef } from "react";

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
