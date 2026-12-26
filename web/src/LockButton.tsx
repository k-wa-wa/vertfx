import { IconButton } from "@nuage/ui";
import { Lock, LockOpen } from "lucide-react";
import { useT } from "./i18n/t";
import { HoldButton } from "./ui/HoldButton";

/** 錠を外すのに押し続ける時間 */
const UNLOCK_MS = 700;

/** 画面を固定する錠。かけるのは 1 回押し、外すのは長押し（演奏中にうっかり外さない） */
export function LockButton({ locked, onLock }: { locked: boolean; onLock: (v: boolean) => void }) {
  const t = useT();
  if (!locked) {
    return (
      <IconButton
        label={t("lock.lockAriaLabel")}
        icon={<LockOpen size={20} aria-hidden="true" />}
        onClick={() => onLock(true)}
      />
    );
  }
  return (
    <HoldButton
      holdMs={UNLOCK_MS}
      icon={<Lock size={16} aria-hidden="true" />}
      onHold={() => onLock(false)}
    >
      {t("lock.unlockLabel")}
    </HoldButton>
  );
}
