"use client";

import { TextField } from "@nuage/ui";
import { useEffect, useRef, useState } from "react";

/**
 * 書いてから確定する入力欄（名前の変更など、1 文字ごとに保存しないもの）。
 * Enter（変換の確定を除く）か欄から離れたときに onCommit を呼び、空なら元の値に戻す。Esc では書いた分を捨てる。
 * 書いている間に value が外から変わっても、書き終わるまで待つ（@nuage/ui に取り込む予定）。
 * hideLabel では見出しを出さず、読み上げにだけ使う（見出しの場所でそのまま名前を書き換えるとき）
 */
export function CommitTextField({
  label,
  value,
  maxLength = 40,
  hideLabel = false,
  autoFocus = false,
  className,
  onCommit,
  onDone,
}: {
  label: string;
  value: string;
  maxLength?: number;
  hideLabel?: boolean;
  autoFocus?: boolean;
  className?: string;
  onCommit: (value: string) => void;
  /** 欄から離れたとき（確定・取り消しのどちらでも） */
  onDone?: () => void;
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
      label={hideLabel ? undefined : label}
      aria-label={hideLabel ? label : undefined}
      className={className}
      autoFocus={autoFocus}
      value={text}
      maxLength={maxLength}
      onFocus={autoFocus ? (e) => e.currentTarget.select() : undefined}
      onChange={(e) => {
        editing.current = true;
        setText(e.target.value);
      }}
      onBlur={() => {
        commit();
        onDone?.();
      }}
      onKeyDown={(e) => {
        if (e.nativeEvent.isComposing) return;
        // 変換を確定する Enter では閉じない
        if (e.key === "Enter") e.currentTarget.blur();
        if (e.key === "Escape") {
          // 取り消しだけにし、外の画面（モーダル）を閉じない
          e.stopPropagation();
          editing.current = false;
          setText(latest.current.value);
          e.currentTarget.blur();
        }
      }}
    />
  );
}
