import type { KeyboardEvent, ReactNode } from "react";
import { presetMatches } from "@web/params";
import type { ModPartSpec, ProductSchematic, SchematicProps } from "@web/schematics/types";

/** 部品ひとつを 1 つのパーツにする（id はパラメータの id と同じ） */
function part(id: string, title: string, description: string): ModPartSpec {
  return { id, ref: id.toUpperCase(), title, description, paramIds: [id] };
}

export const BIGMUFF_PARTS: ModPartSpec[] = [
  // 入力段（Q4）
  part("r2", "入力の直列抵抗", "入力インピーダンスをほぼ決める。大きくするとギターの高域が残るが、入力段に入る信号は減る。"),
  part("c1", "入力の結合コンデンサ", "R2 などと低域の通りを決める（V3 で約 4Hz）。小さくすると低域が薄くなる。"),
  part("r14", "入力段のバイアス", "R9 と分圧して Q4 の動作点を決める。V3 の 47k ではコレクタが約 7V に上がり、大きな入力で非対称に歪む。"),
  part("r9", "入力段の帰還抵抗", "コレクタからベースへの負帰還。小さくすると利得が下がり、動作点も動く。"),
  part("c10", "入力段のミラー容量", "R9 と並列の帰還コンデンサ。高域を約 1.2kHz から削る。小さくすると明るくなる。"),
  part("r13", "入力段のコレクタ抵抗", "大きくすると利得が上がる（V3 76#3 などは 15k）。"),
  part("r22", "入力段のエミッタ抵抗", "大きくすると利得が下がり、音が丸くなる（Green Russian は 390Ω）。"),
  part("c4", "入力段の出力の結合", "SUSTAIN ポットへ送る低域の通りを決める。"),
  part("r23", "SUSTAIN の下の抵抗", "SUSTAIN を絞り切っても信号が残るようにする。大きくすると最小の歪みが増える。"),
  // 1 段目のクリッピング段（Q3）
  part("c5", "1 段目の結合", "R19 と低域の通りを決める。小さくすると低域が歪まず、すっきりする。"),
  part("r19", "1 段目の入力抵抗", "帰還抵抗 R17 との比で利得が決まる。小さくすると歪みが増える（V1 は 8.2k）。"),
  part("r20", "1 段目のバイアス", "R17 と分圧して Q3 の動作点を決める。"),
  part("r17", "1 段目の帰還抵抗", "大きくすると利得が上がり、ダイオードで早くクリップする。"),
  part("c12", "1 段目のミラー容量", "高域を削る帰還コンデンサ。大きくすると太く、小さくするとざらつく。"),
  part("c6", "1 段目のクリップ用の直列コンデンサ", "ダイオードに渡す周波数の帯を決める。小さくすると低域がクリップされず、ざらついた高域の歪みになる（Green Russian は 47n）。"),
  part("r18", "1 段目のコレクタ抵抗", "大きくすると利得が上がる。"),
  part("r21", "1 段目のエミッタ抵抗", "大きくすると利得が下がる。"),
  // 2 段目のクリッピング段（Q2）
  part("c13", "2 段目の結合", "R12 と低域の通りを決める。"),
  part("r12", "2 段目の入力抵抗", "帰還抵抗 R15 との比で利得が決まる。"),
  part("r16", "2 段目のバイアス", "R15 と分圧して Q2 の動作点を決める。"),
  part("r15", "2 段目の帰還抵抗", "大きくすると利得が上がり、波形が四角に近づく。"),
  part("c11", "2 段目のミラー容量", "高域を削る帰還コンデンサ。"),
  part("c7", "2 段目のクリップ用の直列コンデンサ", "ダイオードに渡す周波数の帯を決める。"),
  part("r11", "2 段目のコレクタ抵抗", "大きくすると利得が上がる（V1 は 15k）。"),
  part("r10", "2 段目のエミッタ抵抗", "大きくすると利得が下がる。"),
  // トーン回路
  part("r8", "トーンのローパス抵抗", "C8 とローパスを作る（V3 で約 400Hz）。小さくすると TONE を下げたときも高域が残る。"),
  part("c8", "トーンのローパス容量", "大きくすると TONE を下げたときに、より低い音だけが残る。"),
  part("r5", "トーンのハイパス抵抗", "C9 とハイパスを作る（V3 で約 1.8kHz）。R8 との兼ね合いで中域の凹みの深さが変わる。"),
  part("c9", "トーンのハイパス容量", "大きくするとハイパスの境目が下がり、中域の凹みが浅くなる（10n 前後でほぼ平らな中域）。"),
  // 出力段（Q1）
  part("c3", "出力段の結合", "TONE から出力段への低域の通りを決める。"),
  part("r7", "出力段のバイアス（上）", "R3 と分圧して Q1 のベースの電圧を決める。"),
  part("r3", "出力段のバイアス（下）", "R7 と分圧して Q1 のベースの電圧を決める。"),
  part("r6", "出力段のコレクタ抵抗", "R4 との比で出力段の利得（V3 で約 4.5 倍）が決まる。"),
  part("r4", "出力段のエミッタ抵抗", "小さくすると出力段の利得が上がり、音量が増える。"),
  part("c2", "出力の結合", "VOLUME とアンプの入力へ送る低域の通りを決める。"),
  // 半導体
  {
    id: "diodes",
    ref: "D1〜D4",
    title: "クリップ用ダイオード（2 組の逆並列）",
    description: "順方向電圧と立ち上がりで、歪みの硬さと音量が変わる。ゲルマは柔らかく小さく、LED は硬く大きくクリップする。",
    paramIds: ["diode_is", "diode_n"],
  },
  {
    id: "transistors",
    ref: "Q1〜Q4",
    title: "トランジスタの電流増幅率（4 本とも）",
    description: "hFE が低いと各段の利得と動作点が下がり、歪みが減って荒く・細くなる。",
    paramIds: ["hfe"],
  },
];

const UNIT_SCALE: Record<string, number> = {
  Ω: 1,
  kΩ: 1e3,
  pF: 1e-12,
  nF: 1e-9,
  µF: 1e-6,
};

function trim(x: number): string {
  const s = x >= 100 ? x.toFixed(0) : x >= 10 ? x.toFixed(1) : x.toFixed(2);
  // 小数点以下の 0 だけを削る（470 は 470 のまま、3.90 は 3.9）
  return s.includes(".") ? s.replace(/\.?0+$/, "") : s;
}

/** 部品の値を回路図の表記（39k・470p・1µ）にする */
function formatPart(id: string, props: SchematicProps): string {
  const spec = props.specMap[id];
  if (!spec) return "";
  const si = (props.values[id] ?? spec.default) * (UNIT_SCALE[spec.unit] ?? 1);
  if (spec.unit.endsWith("Ω")) {
    if (si >= 1e6) return `${trim(si / 1e6)}M`;
    if (si >= 1e3) return `${trim(si / 1e3)}k`;
    return trim(si);
  }
  if (si >= 1e-6) return `${trim(si * 1e6)}µ`;
  if (si >= 1e-9) return `${trim(si * 1e9)}n`;
  return `${trim(si * 1e12)}p`;
}

function diodeBadge(props: SchematicProps): string {
  const { values, specMap, presets } = props;
  const matched = presets.find(
    (p) => "diode_is" in p.values && presetMatches(p, values, specMap),
  );
  if (!matched) return "Custom";
  return matched.label.replace(/（純正）$/, "").replace(/^ゲルマ\s+/, "");
}

function hfeBadge(props: SchematicProps): string {
  const v = props.values.hfe ?? props.specMap.hfe?.default ?? 500;
  return `hFE ${v.toFixed(0)}`;
}

function handlePartKeyDown(
  e: KeyboardEvent<SVGGElement>,
  partId: string,
  onSelect: (id: string) => void,
) {
  if (e.key === "Enter" || e.key === " ") {
    e.preventDefault();
    onSelect(partId);
  }
}

/* ------------------------------------------------------------ 記号 */

/** 水平方向の抵抗記号（中心 x, y、全長 24） */
function ResistorH({ x, y }: { x: number; y: number }) {
  return (
    <path
      d={`M ${x - 12} ${y} l 3 -4 l 4 8 l 4 -8 l 4 8 l 4 -8 l 3 4`}
      fill="none"
      strokeWidth={1.6}
      strokeLinejoin="round"
    />
  );
}

/** 垂直方向の抵抗記号（中心 x, y、全長 20） */
function ResistorV({ x, y }: { x: number; y: number }) {
  return (
    <path
      d={`M ${x} ${y - 10} l -3.5 2.5 l 7 3.5 l -7 3.5 l 7 3.5 l -7 3.5 l 3.5 2.5`}
      fill="none"
      strokeWidth={1.6}
      strokeLinejoin="round"
    />
  );
}

/** 水平方向のコンデンサ記号（中心 x, y、極板間 6） */
function CapH({ x, y }: { x: number; y: number }) {
  return (
    <g>
      <line x1={x - 3} y1={y - 7} x2={x - 3} y2={y + 7} strokeWidth={1.8} />
      <line x1={x + 3} y1={y - 7} x2={x + 3} y2={y + 7} strokeWidth={1.8} />
    </g>
  );
}

/** 垂直方向のコンデンサ記号（中心 x, y、極板間 6） */
function CapV({ x, y }: { x: number; y: number }) {
  return (
    <g>
      <line x1={x - 7} y1={y - 3} x2={x + 7} y2={y - 3} strokeWidth={1.8} />
      <line x1={x - 7} y1={y + 3} x2={x + 7} y2={y + 3} strokeWidth={1.8} />
    </g>
  );
}

/** GND 記号（上部接続点 x, y） */
function Gnd({ x, y }: { x: number; y: number }) {
  return (
    <g>
      <line x1={x - 8} y1={y} x2={x + 8} y2={y} strokeWidth={1.6} />
      <line x1={x - 5} y1={y + 3.5} x2={x + 5} y2={y + 3.5} strokeWidth={1.5} />
      <line x1={x - 2} y1={y + 7} x2={x + 2} y2={y + 7} strokeWidth={1.4} />
    </g>
  );
}

/** 電源の印（下端 x, y） */
function Vcc({ x, y }: { x: number; y: number }) {
  return (
    <g>
      <line x1={x - 6} y1={y} x2={x + 6} y2={y} strokeWidth={1.6} />
      <text x={x} y={y - 4} textAnchor="middle" className="schem-tiny" style={{ fontSize: 10 }}>
        +9V
      </text>
    </g>
  );
}

/** 垂直のポット（中心 x, y、全長 20。ワイパーは右から） */
function PotV({ x, y }: { x: number; y: number }) {
  return (
    <g>
      <ResistorV x={x} y={y} />
      <line x1={x + 12} y1={y} x2={x + 5} y2={y} strokeWidth={1.5} />
      <path
        d={`M ${x + 8} ${y - 2.5} L ${x + 4.5} ${y} L ${x + 8} ${y + 2.5}`}
        fill="none"
        strokeWidth={1.4}
      />
    </g>
  );
}

/** 横向きダイオード記号（中心 x, y。left なら左向き） */
function DiodeH({ x, y, left = false }: { x: number; y: number; left?: boolean }) {
  const s = left ? -1 : 1;
  return (
    <g>
      <polygon
        points={`${x - 4 * s},${y - 4.5} ${x - 4 * s},${y + 4.5} ${x + 4 * s},${y}`}
        fill="currentColor"
        stroke="none"
      />
      <line x1={x + 4.5 * s} y1={y - 5} x2={x + 4.5 * s} y2={y + 5} strokeWidth={1.6} />
    </g>
  );
}

/** NPN（ベースの縦棒 x、中心 y。コレクタは x+16, y−16、エミッタは x+16, y+16 へ出る） */
function Npn({ x, y }: { x: number; y: number }) {
  return (
    <g>
      <line x1={x} y1={y - 12} x2={x} y2={y + 12} strokeWidth={2} />
      <line x1={x} y1={y - 6} x2={x + 16} y2={y - 14} strokeWidth={1.6} />
      <line x1={x + 16} y1={y - 14} x2={x + 16} y2={y - 16} strokeWidth={1.6} />
      <line x1={x} y1={y + 6} x2={x + 16} y2={y + 14} strokeWidth={1.6} />
      <line x1={x + 16} y1={y + 14} x2={x + 16} y2={y + 16} strokeWidth={1.6} />
      <polygon
        points={`${x + 15},${y + 13.5} ${x + 8.5},${y + 13.5} ${x + 12},${y + 8}`}
        fill="currentColor"
        stroke="none"
      />
    </g>
  );
}

/* ------------------------------------------------------------ タップできる部品 */

const LABEL_SIZE = 11;
const CHAR_W = 6.4;

interface TapProps {
  id: string;
  props: SchematicProps;
  hit: [number, number, number, number];
  label: string;
  children: ReactNode;
}

function Tap({ id, props, hit, label, children }: TapProps) {
  const { selectedPartId, onSelectPart, modifiedParts } = props;
  const cls = ["schem-part"];
  if (modifiedParts[id]) cls.push("is-mod");
  if (selectedPartId === id) cls.push("is-sel");
  return (
    <g
      className={cls.join(" ")}
      role="button"
      tabIndex={0}
      aria-label={label}
      aria-pressed={selectedPartId === id}
      onClick={() => onSelectPart(id)}
      onKeyDown={(e) => handlePartKeyDown(e, id, onSelectPart)}
    >
      <rect x={hit[0]} y={hit[1]} width={hit[2]} height={hit[3]} rx={4} className="schem-hit" />
      {children}
    </g>
  );
}

function labelText(id: string, props: SchematicProps): string {
  return `${id.toUpperCase()} ${formatPart(id, props)}`;
}

/** 水平の抵抗・コンデンサ（中心 x, y）。ラベルは上か下 */
function HPart({
  id,
  x,
  y,
  props,
  below = false,
}: {
  id: string;
  x: number;
  y: number;
  props: SchematicProps;
  below?: boolean;
}) {
  const text = labelText(id, props);
  const w = Math.max(30, text.length * CHAR_W);
  const ly = below ? y + 20 : y - 11;
  const top = below ? y - 9 : y - 20;
  return (
    <Tap id={id} props={props} hit={[x - w / 2 - 2, top, w + 4, 29]} label={text}>
      {id.startsWith("r") ? <ResistorH x={x} y={y} /> : <CapH x={x} y={y} />}
      <text x={x} y={ly} textAnchor="middle" className="schem-part-ref" style={{ fontSize: LABEL_SIZE }}>
        {text}
      </text>
    </Tap>
  );
}

/** 垂直の抵抗・コンデンサ（中心 x, y）。ラベルは左か右 */
function VPart({
  id,
  x,
  y,
  props,
  left = false,
}: {
  id: string;
  x: number;
  y: number;
  props: SchematicProps;
  left?: boolean;
}) {
  const text = labelText(id, props);
  const w = text.length * CHAR_W;
  const lx = left ? x - 9 : x + 9;
  const hx = left ? x - 9 - w - 2 : x - 9;
  return (
    <Tap id={id} props={props} hit={[hx, y - 12, w + 13, 24]} label={text}>
      {id.startsWith("r") ? <ResistorV x={x} y={y} /> : <CapV x={x} y={y} />}
      <text
        x={lx}
        y={y + 4}
        textAnchor={left ? "end" : "start"}
        className="schem-part-ref"
        style={{ fontSize: LABEL_SIZE }}
      >
        {text}
      </text>
    </Tap>
  );
}

/* ------------------------------------------------------------ エミッタ接地の段（Q4・Q3・Q2） */

interface StageProps {
  props: SchematicProps;
  /** 段の上端 */
  top: number;
  q: string;
  /** 入力の 2 部品（左から）。前の行の終わりに描いた段では省く */
  inputs?: [string, string];
  rBias: string;
  rFb: string;
  cFb: string;
  rC: string;
  rE: string;
  /** クリップ用の直列コンデンサと、ダイオードの番号（入力段には無い） */
  clip?: { c: string; ref: string };
}

/**
 * 段の座標: 帰還の 3 本は top+38（C とダイオード）・top+68（ミラー容量）・top+98（帰還抵抗）、
 * ベースの線は top+126。ベースの節点は x=130、トランジスタは x=250、コレクタの節点は x=266〜300。
 */
function CeStage({ props, top: t, q, inputs, rBias, rFb, cFb, rC, rE, clip }: StageProps) {
  const yb = t + 126;
  const y1 = t + 38;
  const y2 = t + 68;
  const y3 = t + 98;
  return (
    <g>
      <g className="schem-fixed">
        {/* 入力 → ベース */}
        {inputs ? (
          <>
            <line x1={20} y1={yb} x2={28} y2={yb} />
            <line x1={52} y1={yb} x2={82} y2={yb} />
            <line x1={106} y1={yb} x2={250} y2={yb} />
          </>
        ) : (
          <line x1={20} y1={yb} x2={250} y2={yb} />
        )}
        <circle cx={130} cy={yb} r={2} className="schem-dot" />
        {/* ベースのバイアス → GND */}
        <line x1={130} y1={yb} x2={130} y2={yb + 10} />
        <line x1={130} y1={yb + 30} x2={130} y2={yb + 36} />
        <Gnd x={130} y={yb + 36} />
        {/* 帰還の左の縦線（ベース） */}
        <line x1={130} y1={yb} x2={130} y2={clip ? y1 : y2} />
        <circle cx={130} cy={y2} r={2} className="schem-dot" />
        <circle cx={130} cy={y3} r={2} className="schem-dot" />
        {/* 帰還の右の縦線（コレクタ） */}
        <line x1={300} y1={clip ? y1 : y2} x2={300} y2={y3} />
        <circle cx={300} cy={y2} r={2} className="schem-dot" />
        {/* ミラー容量と帰還抵抗の線 */}
        <line x1={130} y1={y2} x2={197} y2={y2} />
        <line x1={203} y1={y2} x2={300} y2={y2} />
        <line x1={130} y1={y3} x2={188} y2={y3} />
        <line x1={212} y1={y3} x2={330} y2={y3} />
        <circle cx={266} cy={y3} r={2} className="schem-dot" />
        <circle cx={300} cy={y3} r={2} className="schem-dot" />
        {/* コレクタの縦線 */}
        <line x1={266} y1={yb - 16} x2={266} y2={y3} />
        {/* コレクタ抵抗 → +9V（x=330） */}
        <circle cx={330} cy={y3} r={2} className="schem-dot" />
        <line x1={330} y1={y3} x2={330} y2={y2 + 10} />
        <line x1={330} y1={y2 - 10} x2={330} y2={y1 - 6} />
        <Vcc x={330} y={y1 - 6} />
        {/* エミッタ抵抗 → GND */}
        <line x1={266} y1={yb + 16} x2={266} y2={yb + 22} />
        <line x1={266} y1={yb + 42} x2={266} y2={yb + 46} />
        <Gnd x={266} y={yb + 46} />
        {clip && (
          <>
            <line x1={130} y1={y1} x2={167} y2={y1} />
            <line x1={173} y1={y1} x2={222} y2={y1} />
            <polyline points={`222,${y1 - 8} 222,${y1 + 8}`} fill="none" />
            <polyline points={`268,${y1 - 8} 268,${y1 + 8}`} fill="none" />
            <line x1={268} y1={y1} x2={300} y2={y1} />
            <circle cx={222} cy={y1} r={2} className="schem-dot" />
            <circle cx={268} cy={y1} r={2} className="schem-dot" />
          </>
        )}
      </g>
      {inputs && (
        <>
          <HPart id={inputs[0]} x={40} y={yb} props={props} />
          <HPart id={inputs[1]} x={94} y={yb} props={props} below />
        </>
      )}
      <VPart id={rBias} x={130} y={yb + 20} props={props} />
      <HPart id={cFb} x={200} y={y2} props={props} />
      <HPart id={rFb} x={200} y={y3} props={props} />
      <VPart id={rC} x={330} y={y2} props={props} />
      <VPart id={rE} x={266} y={yb + 32} props={props} />
      {clip && (
        <>
          <HPart id={clip.c} x={170} y={y1} props={props} />
          <Tap
            id="diodes"
            props={props}
            hit={[218, y1 - 30, 54, 41]}
            label={`${clip.ref} ${diodeBadge(props)}`}
          >
            <polyline points={`222,${y1 - 8} 268,${y1 - 8}`} fill="none" className="schem-part-wire" />
            <polyline points={`222,${y1 + 8} 268,${y1 + 8}`} fill="none" className="schem-part-wire" />
            <DiodeH x={245} y={y1 - 8} />
            <DiodeH x={245} y={y1 + 8} left />
            <text
              x={245}
              y={y1 - 18}
              textAnchor="middle"
              className="schem-part-ref"
              style={{ fontSize: LABEL_SIZE }}
            >
              {clip.ref}
            </text>
          </Tap>
        </>
      )}
      <Tap
        id="transistors"
        props={props}
        hit={[244, yb - 18, 66, 36]}
        label={`${q} ${hfeBadge(props)}`}
      >
        <Npn x={250} y={yb} />
        <text x={272} y={yb + 4} className="schem-part-ref" style={{ fontSize: LABEL_SIZE }}>
          {q}
        </text>
      </Tap>
    </g>
  );
}

/** 段の背景と見出し */
function StageBox({ x, y, w, h, title }: { x: number; y: number; w: number; h: number; title: string }) {
  return (
    <g className="schem-stages">
      <rect x={x} y={y} width={w} height={h} rx={8} />
      <text x={x + 8} y={y + 16}>
        {title}
      </text>
    </g>
  );
}

/** 段の右端から次の段の左端へ折り返す線（y1 から y2 へ） */
function Wrap({ y1, y2, gap }: { y1: number; y2: number; gap: number }) {
  return (
    <g className="schem-fixed">
      <path
        d={`M 466 ${y1} L 474 ${y1} L 474 ${gap} L 8 ${gap} L 8 ${y2} L 20 ${y2}`}
        fill="none"
        className="schem-wrap"
      />
      <polygon points={`17,${y2 - 4} 23,${y2} 17,${y2 + 4}`} className="schem-arrow" />
    </g>
  );
}

const ROW = 182;
const R1 = 8;
const R2 = R1 + ROW + 8;
const R3 = R2 + ROW + 8;
const R4 = R3 + ROW + 8;

export function BigMuffSchematic(props: SchematicProps) {
  const t4 = R4;
  return (
    <svg
      className="schem-svg"
      viewBox={`0 0 480 ${R4 + 176}`}
      role="img"
      aria-label="Big Muff π V3 回路図"
    >
      <StageBox x={20} y={R1} w={340} h={ROW} title="入力段（Q4）" />
      <StageBox x={366} y={R1} w={100} h={ROW} title="SUSTAIN" />
      <StageBox x={20} y={R2} w={446} h={ROW} title="1 段目のクリッピング段（Q3）" />
      <StageBox x={20} y={R3} w={446} h={ROW} title="2 段目のクリッピング段（Q2）" />
      <StageBox x={20} y={R4} w={218} h={168} title="トーン回路" />
      <StageBox x={244} y={R4} w={222} h={168} title="出力段（Q1）" />

      {/* ------------------------------------------------ 1 行目: 入力段と SUSTAIN */}
      <g className="schem-fixed">
        <circle cx={12} cy={R1 + 126} r={4} className="schem-term" />
        <text x={12} y={R1 + 112} textAnchor="middle" className="schem-term-label">
          IN
        </text>
        <line x1={16} y1={R1 + 126} x2={20} y2={R1 + 126} />
        {/* コレクタ → C4 → SUSTAIN の上端 */}
        <line x1={330} y1={R1 + 98} x2={369} y2={R1 + 98} />
        <polyline points={`375,${R1 + 98} 420,${R1 + 98} 420,${R1 + 108}`} fill="none" />
        <PotV x={420} y={R1 + 118} />
        <text x={444} y={R1 + 144} textAnchor="middle" className="schem-val" style={{ fontSize: 10 }}>
          100kB
        </text>
        <line x1={420} y1={R1 + 128} x2={420} y2={R1 + 150} />
        <line x1={420} y1={R1 + 170} x2={420} y2={R1 + 172} />
        <Gnd x={420} y={R1 + 172} />
        <line x1={432} y1={R1 + 118} x2={466} y2={R1 + 118} />
      </g>
      <CeStage
        props={props}
        top={R1}
        q="Q4"
        inputs={["r2", "c1"]}
        rBias="r14"
        rFb="r9"
        cFb="c10"
        rC="r13"
        rE="r22"
      />
      <HPart id="c4" x={372} y={R1 + 98} props={props} below />
      <VPart id="r23" x={420} y={R1 + 160} props={props} left />
      <Wrap y1={R1 + 118} y2={R2 + 126} gap={R2 - 4} />

      {/* ------------------------------------------------ 2 行目: 1 段目のクリッピング段 */}
      <CeStage
        props={props}
        top={R2}
        q="Q3"
        inputs={["c5", "r19"]}
        rBias="r20"
        rFb="r17"
        cFb="c12"
        rC="r18"
        rE="r21"
        clip={{ c: "c6", ref: "D3/D4" }}
      />
      <g className="schem-fixed">
        <line x1={330} y1={R2 + 98} x2={365} y2={R2 + 98} />
        <line x1={371} y1={R2 + 98} x2={412} y2={R2 + 98} />
        <line x1={436} y1={R2 + 98} x2={466} y2={R2 + 98} />
      </g>
      <HPart id="c13" x={368} y={R2 + 98} props={props} below />
      <HPart id="r12" x={424} y={R2 + 98} props={props} />
      <Wrap y1={R2 + 98} y2={R3 + 126} gap={R3 - 4} />

      {/* ------------------------------------------------ 3 行目: 2 段目のクリッピング段 */}
      <CeStage
        props={props}
        top={R3}
        q="Q2"
        rBias="r16"
        rFb="r15"
        cFb="c11"
        rC="r11"
        rE="r10"
        clip={{ c: "c7", ref: "D1/D2" }}
      />
      <g className="schem-fixed">
        <line x1={330} y1={R3 + 98} x2={466} y2={R3 + 98} />
      </g>
      <Wrap y1={R3 + 98} y2={t4 + 84} gap={t4 - 4} />

      {/* ------------------------------------------------ 4 行目: トーン回路と出力段 */}
      <g className="schem-fixed">
        {/* 分岐: 上は C9 → R5（ハイパス）、下は R8 → C8（ローパス） */}
        <line x1={20} y1={t4 + 84} x2={40} y2={t4 + 84} />
        <circle cx={40} cy={t4 + 84} r={2} className="schem-dot" />
        <line x1={40} y1={t4 + 44} x2={40} y2={t4 + 124} />
        <line x1={40} y1={t4 + 44} x2={69} y2={t4 + 44} />
        <line x1={75} y1={t4 + 44} x2={186} y2={t4 + 44} />
        <circle cx={150} cy={t4 + 44} r={2} className="schem-dot" />
        <line x1={150} y1={t4 + 44} x2={150} y2={t4 + 74} />
        <line x1={186} y1={t4 + 44} x2={186} y2={t4 + 50} />
        <line x1={186} y1={t4 + 70} x2={186} y2={t4 + 72} />
        <Gnd x={186} y={t4 + 72} />
        <line x1={40} y1={t4 + 124} x2={60} y2={t4 + 124} />
        <line x1={84} y1={t4 + 124} x2={150} y2={t4 + 124} />
        <circle cx={124} cy={t4 + 124} r={2} className="schem-dot" />
        <line x1={124} y1={t4 + 124} x2={124} y2={t4 + 137} />
        <line x1={124} y1={t4 + 143} x2={124} y2={t4 + 150} />
        <Gnd x={124} y={t4 + 150} />
        <line x1={150} y1={t4 + 124} x2={150} y2={t4 + 94} />
        <PotV x={150} y={t4 + 84} />
        <text x={142} y={t4 + 74} textAnchor="end" className="schem-val" style={{ fontSize: 10 }}>
          TONE
        </text>
        <text x={142} y={t4 + 104} textAnchor="end" className="schem-val" style={{ fontSize: 10 }}>
          100kB
        </text>
        {/* ワイパー → C3 → 出力段 */}
        <line x1={162} y1={t4 + 84} x2={255} y2={t4 + 84} />
        <line x1={261} y1={t4 + 84} x2={290} y2={t4 + 84} />
        {/* Q1 のベース: R7 → +9V、R3 → GND */}
        <circle cx={290} cy={t4 + 84} r={2} className="schem-dot" />
        <line x1={290} y1={t4 + 84} x2={290} y2={t4 + 66} />
        <line x1={290} y1={t4 + 46} x2={290} y2={t4 + 38} />
        <Vcc x={290} y={t4 + 38} />
        <line x1={290} y1={t4 + 84} x2={290} y2={t4 + 112} />
        <line x1={290} y1={t4 + 132} x2={290} y2={t4 + 140} />
        <Gnd x={290} y={t4 + 140} />
        <circle cx={290} cy={t4 + 100} r={2} className="schem-dot" />
        <line x1={290} y1={t4 + 100} x2={354} y2={t4 + 100} />
        {/* コレクタ: R6 → +9V、C2 → VOLUME */}
        <line x1={370} y1={t4 + 84} x2={370} y2={t4 + 70} />
        <circle cx={370} cy={t4 + 70} r={2} className="schem-dot" />
        <line x1={370} y1={t4 + 70} x2={370} y2={t4 + 66} />
        <line x1={370} y1={t4 + 46} x2={370} y2={t4 + 38} />
        <Vcc x={370} y={t4 + 38} />
        <line x1={370} y1={t4 + 70} x2={403} y2={t4 + 70} />
        <polyline points={`409,${t4 + 70} 440,${t4 + 70} 440,${t4 + 84}`} fill="none" />
        <PotV x={440} y={t4 + 94} />
        <line x1={440} y1={t4 + 104} x2={440} y2={t4 + 140} />
        <Gnd x={440} y={t4 + 140} />
        <text x={440} y={t4 + 162} textAnchor="middle" className="schem-val" style={{ fontSize: 10 }}>
          VOLUME 100kB
        </text>
        <line x1={452} y1={t4 + 94} x2={462} y2={t4 + 94} />
        <circle cx={466} cy={t4 + 94} r={4} className="schem-term" />
        <text x={466} y={t4 + 116} textAnchor="middle" className="schem-term-label">
          OUT
        </text>
        {/* エミッタ: R4 → GND */}
        <line x1={370} y1={t4 + 116} x2={370} y2={t4 + 120} />
        <line x1={370} y1={t4 + 140} x2={370} y2={t4 + 144} />
        <Gnd x={370} y={t4 + 144} />
      </g>
      <HPart id="c9" x={72} y={t4 + 44} props={props} />
      <HPart id="r8" x={72} y={t4 + 124} props={props} below />
      <VPart id="c8" x={124} y={t4 + 140} props={props} />
      <VPart id="r5" x={186} y={t4 + 60} props={props} />
      <HPart id="c3" x={258} y={t4 + 84} props={props} below />
      <VPart id="r7" x={290} y={t4 + 56} props={props} left />
      <VPart id="r3" x={290} y={t4 + 122} props={props} left />
      <VPart id="r6" x={370} y={t4 + 56} props={props} left />
      <VPart id="r4" x={370} y={t4 + 130} props={props} />
      <HPart id="c2" x={406} y={t4 + 70} props={props} />
      <Tap id="transistors" props={props} hit={[348, t4 + 82, 62, 36]} label={`Q1 ${hfeBadge(props)}`}>
        <Npn x={354} y={t4 + 100} />
        <text x={376} y={t4 + 104} className="schem-part-ref" style={{ fontSize: LABEL_SIZE }}>
          Q1
        </text>
      </Tap>
    </svg>
  );
}

export const BIGMUFF_SCHEMATIC: ProductSchematic = {
  parts: BIGMUFF_PARTS,
  Diagram: BigMuffSchematic,
  hint: "光っている部品をタップすると、値を替えられる。上の「回路ごと替える」で年代違いの定数にまとめて替えられる。",
};
