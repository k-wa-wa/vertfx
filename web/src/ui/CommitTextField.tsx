"use client";

import { TextField } from "@nuage/ui";
import { useEffect, useRef, useState } from "react";

/**
 * 書いてから確定する入力欄（名前の変更など、1 文字ごとに保存しないもの）。
 * Enter（変換の確定を除く）か欄から離れたときに onCommit を呼び、空なら元の値に戻す。
 * 書いている間に value が外から変わっても、書き終わるまで待つ（@nuage/ui に取り込む予定）
 */
export function CommitTextField({
  label,
  value,
  maxLength = 40,
  onCommit,
}: {
  label: string;
  value: string;
  maxLength?: number;
  onCommit: (value: string) => void;
}) {
  const [text, setText] = useState(value);
  const editing = useRef(false);
  const latest = useRef({ text, value, onCommit });
  latest.current = { text, value, onCommit };

  // 他の端末での変更は、書いている間は待つ
  useEffect(() => {
    if (!editing.current) setText(value);
  }, [value]);

  const commit = () => {
    if (!editing.current) return;
    editing.current = false;
    const { text: t, value: v, onCommit: done } = latest.current;
    const name = t.trim();
    if (name === "") setText(v);
    else if (name !== v) done(name);
  };
  // 書きかけのまま画面を閉じても確定する
  const commitRef = useRef(commit);
  commitRef.current = commit;
  useEffect(() => () => commitRef.current(), []);

  return (
    <TextField
      label={label}
      value={text}
      maxLength={maxLength}
      onChange={(e) => {
        editing.current = true;
        setText(e.target.value);
      }}
      onBlur={commit}
      onKeyDown={(e) => {
        // 変換を確定する Enter では閉じない
        if (e.key === "Enter" && !e.nativeEvent.isComposing) e.currentTarget.blur();
      }}
    />
  );
}
