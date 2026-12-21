import { TextField } from "@nuage/ui";
import { useEffect, useRef, useState } from "react";

/** 名前の入力欄。離れたとき・Enter で確定し、空なら元に戻す */
export function NameField({
  label,
  value,
  onCommit,
}: {
  label: string;
  value: string;
  onCommit: (name: string) => void;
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
      maxLength={40}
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
