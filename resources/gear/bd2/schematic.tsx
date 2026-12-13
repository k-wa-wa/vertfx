import type { KeyboardEvent } from "react";
import { presetMatches } from "@web/params";
import type { ModPartSpec, ProductSchematic, SchematicProps } from "@web/schematics/types";

export const BD2_PARTS: ModPartSpec[] = [
  {
    id: "jfet",
    ref: "J2〜J5",
    title: "差動対の JFET（ゲイン段 1・2）",
    description: "IDSS と |Vp| で差動対の電流と飽和感が変わり、歪みの立ち上がりと厚みが動く。",
    paramIds: ["jfet_idss", "jfet_vp"],
  },
  {
    id: "diode",
    ref: "D1〜D4",
    title: "クリップ用ダイオード（各向き 2 本直列）",
    description: "順方向電圧 Vf と立ち上がりのカーブで、歪みの硬さ・コンプ感・倍音が変わる。",
    paramIds: ["diode_is", "diode_n"],
  },
  {
    id: "c15",
    ref: "C15",
    title: "トーン回路の低域の通り",
    description: "大きくすると低域が通って太くなる（Keeley の Phat Mod で増やすコンデンサ）。",
    paramIds: ["tone_cap_nf"],
  },
];

function stripParenSuffix(label: string): string {
  return label.replace(/（純正）$/, "");
}

function formatNf(nf: number): string {
  const digits = nf >= 100 ? 0 : nf >= 10 ? 0 : 1;
  return `${nf.toFixed(digits)}nF`;
}

function partStatusBadge(partId: string, props: SchematicProps): string {
  const { values, specMap, presets } = props;
  if (partId === "c15") {
    const nf = values.tone_cap_nf ?? specMap.tone_cap_nf?.default ?? 18;
    return formatNf(nf);
  }
  const key = partId === "diode" ? "diode_is" : "jfet_idss";
  const matched = presets.find((p) => key in p.values && presetMatches(p, values, specMap));
  if (matched) {
    return stripParenSuffix(matched.label).replace(/^ゲルマ\s+/, "");
  }
  return "Custom";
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

/** ポテンショメータ（水平抵抗 + 中央ワイパ矢印） */
function PotH({ x, y }: { x: number; y: number }) {
  return (
    <g>
      <ResistorH x={x} y={y} />
      <line x1={x} y1={y - 11} x2={x} y2={y - 4} strokeWidth={1.5} />
      <path
        d={`M ${x - 2.5} ${y - 7} L ${x} ${y - 3.5} L ${x + 2.5} ${y - 7}`}
        fill="none"
        strokeWidth={1.4}
      />
    </g>
  );
}

/** JFET 簡易シンボル（左がゲート、上がドレイン、下がソース） */
function JfetSym({ x, y, mirror = false }: { x: number; y: number; mirror?: boolean }) {
  const dir = mirror ? -1 : 1;
  return (
    <g>
      <line x1={x + 3 * dir} y1={y - 9} x2={x + 3 * dir} y2={y + 9} strokeWidth={2} />
      <line x1={x + 3 * dir} y1={y - 6} x2={x + 10 * dir} y2={y - 6} strokeWidth={1.5} />
      <line x1={x + 10 * dir} y1={y - 6} x2={x + 10 * dir} y2={y - 13} strokeWidth={1.5} />
      <line x1={x + 3 * dir} y1={y + 6} x2={x + 10 * dir} y2={y + 6} strokeWidth={1.5} />
      <line x1={x + 10 * dir} y1={y + 6} x2={x + 10 * dir} y2={y + 13} strokeWidth={1.5} />
      <line x1={x - 8 * dir} y1={y} x2={x + 2 * dir} y2={y} strokeWidth={1.5} />
      <path
        d={`M ${x - 2 * dir} ${y - 2.5} L ${x + 2 * dir} ${y} L ${x - 2 * dir} ${y + 2.5}`}
        fill="none"
        strokeWidth={1.4}
      />
    </g>
  );
}

/** PNP BJT シンボル（左がベース、上がエミッタ、下がコレクタ） */
function PnpSym({ x, y }: { x: number; y: number }) {
  return (
    <g>
      <line x1={x - 3} y1={y - 9} x2={x - 3} y2={y + 9} strokeWidth={2} />
      <line x1={x - 10} y1={y} x2={x - 3} y2={y} strokeWidth={1.5} />
      <line x1={x - 3} y1={y - 5} x2={x + 7} y2={y - 12} strokeWidth={1.5} />
      <line x1={x - 3} y1={y + 5} x2={x + 7} y2={y + 12} strokeWidth={1.5} />
      <path
        d={`M ${x + 3} ${y - 11.5} L ${x + 0.5} ${y - 7} L ${x + 5} ${y - 8}`}
        fill="none"
        strokeWidth={1.3}
      />
    </g>
  );
}

/** 縦方向ダイオード記号 */
function DiodeV({ x, y, up = false }: { x: number; y: number; up?: boolean }) {
  const s = up ? -1 : 1;
  return (
    <g>
      <polygon
        points={`${x - 4.5},${y - 4 * s} ${x + 4.5},${y - 4 * s} ${x},${y + 4 * s}`}
        fill="currentColor"
        stroke="none"
      />
      <line x1={x - 5} y1={y + 4.5 * s} x2={x + 5} y2={y + 4.5 * s} strokeWidth={1.6} />
    </g>
  );
}

export function Bd2Schematic(props: SchematicProps) {
  const { selectedPartId, onSelectPart, modifiedParts } = props;

  const partClass = (id: string) => {
    const cls = ["schem-part"];
    if (modifiedParts[id]) cls.push("is-mod");
    if (selectedPartId === id) cls.push("is-sel");
    return cls.join(" ");
  };

  const jfetBadge = partStatusBadge("jfet", props);
  const diodeBadge = partStatusBadge("diode", props);
  const c15Badge = partStatusBadge("c15", props);

  return (
    <svg
      className="schem-svg"
      viewBox="0 0 480 572"
      role="img"
      aria-label="BD-2 簡略回路図"
    >
      {/* ------------------------------------------------------------ 段の背景ボックス */}
      <g className="schem-stages">
        <rect x={28} y={8} width={164} height={166} rx={8} />
        <text x={36} y={24}>入力バッファ</text>

        <rect x={198} y={8} width={268} height={166} rx={8} />
        <text x={206} y={24}>ゲイン段 1</text>

        <rect x={20} y={188} width={242} height={178} rx={8} />
        <text x={28} y={204}>固定トーンスタック＋クリッパー</text>

        <rect x={268} y={188} width={198} height={178} rx={8} />
        <text x={276} y={204}>ゲイン段 2</text>

        <rect x={20} y={376} width={326} height={182} rx={8} />
        <text x={28} y={392}>トーン回路＋LEVEL</text>

        <rect x={352} y={376} width={114} height={182} rx={8} />
        <text x={360} y={392}>ピークフィルタ</text>
      </g>

      {/* ------------------------------------------------------------ 静的な配線と固定部品 */}
      <g className="schem-fixed">
        {/* === 上段: IN -> 入力バッファ (J1) === */}
        <circle cx={12} cy={88} r={4} className="schem-term" />
        <text x={12} y={74} textAnchor="middle" className="schem-term-label">IN</text>
        <line x1={16} y1={88} x2={38} y2={88} />
        <ResistorH x={50} y={88} />
        <text x={50} y={71} textAnchor="middle" className="schem-val">R1 10k</text>
        <line x1={62} y1={88} x2={81} y2={88} />
        <CapH x={84} y={88} />
        <text x={84} y={110} textAnchor="middle" className="schem-val">C1 47n</text>
        <line x1={87} y1={88} x2={114} y2={88} />

        {/* J1 フォロワ */}
        <JfetSym x={122} y={88} />
        <text x={115} y={69} textAnchor="middle" className="schem-val">J1</text>
        <line x1={132} y1={75} x2={132} y2={61} />
        <text x={132} y={55} textAnchor="middle" className="schem-tiny">+8V</text>
        {/* J1 ソース -> R3 10k -> GND, 右へ C2 100n */}
        <line x1={132} y1={101} x2={132} y2={118} />
        <ResistorV x={132} y={128} />
        <text x={121} y={132} textAnchor="end" className="schem-val">R3 10k</text>
        <line x1={132} y1={138} x2={132} y2={152} />
        <Gnd x={132} y={152} />

        <circle cx={132} cy={101} r={2} className="schem-dot" />
        <line x1={132} y1={101} x2={160} y2={101} />
        <CapH x={163} y={101} />
        <text x={164} y={84} textAnchor="middle" className="schem-val">C2 100n</text>
        <polyline points="166,101 202,101 202,90 218,90" fill="none" />

        {/* === 上段: ゲイン段 1 === */}
        {/* テール R5 4k7（光る枠の下に出す） */}
        <line x1={250} y1={126} x2={250} y2={134} />
        <ResistorV x={250} y={144} />
        <text x={259} y={148} className="schem-val">R5 4k7</text>
        <line x1={250} y1={154} x2={250} y2={161} />
        <Gnd x={250} y={161} />

        {/* J2/J3 ドレイン電源・R6 2k2・Q1 への接続 */}
        <line x1={236} y1={77} x2={236} y2={58} />
        <text x={242} y={51} textAnchor="middle" className="schem-tiny">R6 2k2</text>
        <polyline points="236,60 380,60 380,78" fill="none" />

        {/* 帰還ループ (GAIN A250K + R8 22k -> J3 ゲート) */}
        <line x1={397} y1={90} x2={466} y2={90} />
        <circle cx={455} cy={90} r={2} className="schem-dot" />
        <line x1={455} y1={90} x2={455} y2={40} />
        <line x1={455} y1={40} x2={420} y2={40} />
        <PotH x={408} y={40} />
        <text x={408} y={24} textAnchor="middle" className="schem-val">GAIN A250K</text>
        <line x1={396} y1={40} x2={358} y2={40} />
        <ResistorH x={346} y={40} />
        <text x={346} y={24} textAnchor="middle" className="schem-tiny">R8 22k</text>
        <polyline points="334,40 310,40 310,90 282,90" fill="none" />

        {/* −入力から GND へ R9 1k5 ＋ C5 150n */}
        <circle cx={310} cy={90} r={2} className="schem-dot" />
        <line x1={310} y1={90} x2={310} y2={106} />
        <ResistorV x={310} y={116} />
        <text x={319} y={120} className="schem-tiny">R9 1k5</text>
        <line x1={310} y1={126} x2={310} y2={138} />
        <CapV x={310} y={141} />
        <text x={319} y={145} className="schem-tiny">C5 150n</text>
        <line x1={310} y1={144} x2={310} y2={156} />
        <Gnd x={310} y={156} />

        {/* Q1 2N5087（ラベルは出力線より下の右空きに配置） */}
        <PnpSym x={390} y={78} />
        <line x1={397} y1={66} x2={397} y2={56} />
        <text x={406} y={104} className="schem-val">Q1</text>
        <text x={406} y={116} className="schem-tiny">2N5087</text>
        <line x1={397} y1={90} x2={397} y2={126} />
        <ResistorV x={397} y={136} />
        <text x={406} y={140} className="schem-val">R7 2k2</text>
        <line x1={397} y1={146} x2={397} y2={156} />
        <Gnd x={397} y={156} />
        <circle cx={397} cy={90} r={2} className="schem-dot" />

        {/* === 折り返し 1 -> 2 === */}
        <path
          d="M 466 90 L 474 90 L 474 181 L 8 181 L 8 260 L 20 260"
          fill="none"
          className="schem-wrap"
        />
        <polygon points="17,256 23,260 17,264" className="schem-arrow" />

        {/* === 中段: 固定トーンスタック＋クリッパー === */}
        {/* 主線: R10 100k -> C7 100n -> T */}
        <line x1={20} y1={260} x2={44} y2={260} />
        <circle cx={34} cy={260} r={2} className="schem-dot" />
        <ResistorH x={56} y={260} />
        <text x={56} y={248} textAnchor="middle" className="schem-val">R10 100k</text>
        <line x1={68} y1={260} x2={113} y2={260} />
        <circle cx={85} cy={260} r={2} className="schem-dot" />
        <CapH x={116} y={260} />
        <text x={116} y={248} textAnchor="middle" className="schem-val">C7 100n</text>
        <line x1={119} y1={260} x2={240} y2={260} />

        {/* 上バイパス C6 220p - R13 330k */}
        <line x1={34} y1={260} x2={34} y2={230} />
        <line x1={34} y1={230} x2={53} y2={230} />
        <CapH x={56} y={230} />
        <text x={56} y={219} textAnchor="middle" className="schem-tiny">C6 220p</text>
        <line x1={59} y1={230} x2={102} y2={230} />
        <ResistorH x={114} y={230} />
        <text x={114} y={219} textAnchor="middle" className="schem-tiny">R13 330k</text>
        <line x1={126} y1={230} x2={140} y2={230} />
        <line x1={140} y1={230} x2={140} y2={260} />
        <circle cx={140} cy={260} r={2} className="schem-dot" />

        {/* 下シャント C8 47n - R11 15k - GND */}
        <line x1={85} y1={260} x2={85} y2={288} />
        <CapV x={85} y={291} />
        <text x={74} y={295} textAnchor="end" className="schem-tiny">C8 47n</text>
        <line x1={85} y1={294} x2={85} y2={314} />
        <ResistorV x={85} y={324} />
        <text x={74} y={328} textAnchor="end" className="schem-tiny">R11 15k</text>
        <line x1={85} y1={334} x2={85} y2={348} />
        <Gnd x={85} y={348} />

        {/* ノード T -> C9 2n2 -> ゲイン段 2 */}
        <circle cx={178} cy={260} r={2} className="schem-dot" />
        <CapH x={243} y={260} />
        <text x={244} y={248} textAnchor="middle" className="schem-val">C9 2n2</text>
        <polyline points="246,260 278,260 278,268 286,268" fill="none" />

        {/* === 中段: ゲイン段 2 === */}
        {/* テール R15 4k7（光る枠の下に出す） */}
        <line x1={316} y1={304} x2={316} y2={314} />
        <ResistorV x={316} y={324} />
        <text x={307} y={328} textAnchor="end" className="schem-val">R15 4k7</text>
        <line x1={316} y1={334} x2={316} y2={348} />
        <Gnd x={316} y={348} />

        {/* J4/J5 -> Q2 */}
        <line x1={304} y1={255} x2={304} y2={236} />
        <text x={304} y={229} textAnchor="middle" className="schem-tiny">R16 2k2</text>
        <polyline points="304,238 403,238 403,256" fill="none" />

        {/* 帰還 GAIN + R18 33k -> J5 ゲート */}
        <line x1={420} y1={268} x2={466} y2={268} />
        <circle cx={455} cy={268} r={2} className="schem-dot" />
        <line x1={455} y1={268} x2={455} y2={220} />
        <line x1={455} y1={220} x2={446} y2={220} />
        <PotH x={434} y={220} />
        <text x={434} y={205} textAnchor="middle" className="schem-tiny">GAIN</text>
        <line x1={422} y1={220} x2={396} y2={220} />
        <ResistorH x={384} y={220} />
        <text x={384} y={205} textAnchor="middle" className="schem-tiny">R18 33k</text>
        <polyline points="372,220 362,220 362,268 346,268" fill="none" />

        {/* −入力から GND へ R19 2k2 ＋ C12 1u */}
        <circle cx={362} cy={268} r={2} className="schem-dot" />
        <line x1={362} y1={268} x2={362} y2={284} />
        <ResistorV x={362} y={294} />
        <text x={369} y={298} className="schem-tiny">R19 2k2</text>
        <line x1={362} y1={304} x2={362} y2={316} />
        <CapV x={362} y={319} />
        <text x={369} y={323} className="schem-tiny">C12 1u</text>
        <line x1={362} y1={322} x2={362} y2={342} />
        <Gnd x={362} y={342} />

        {/* Q2 2N5087 */}
        <PnpSym x={413} y={256} />
        <line x1={420} y1={244} x2={420} y2={234} />
        <text x={427} y={282} className="schem-val">Q2</text>
        <text x={427} y={294} className="schem-tiny">2N5087</text>
        <line x1={420} y1={268} x2={420} y2={310} />
        <ResistorV x={420} y={320} />
        <text x={427} y={324} className="schem-val">R17 2k2</text>
        <line x1={420} y1={330} x2={420} y2={344} />
        <Gnd x={420} y={344} />
        <circle cx={420} cy={268} r={2} className="schem-dot" />

        {/* === 折り返し 2 -> 3 === */}
        <path
          d="M 466 268 L 474 268 L 474 373 L 8 373 L 8 450 L 20 450"
          fill="none"
          className="schem-wrap"
        />
        <polygon points="17,446 23,450 17,454" className="schem-arrow" />

        {/* === 下段: トーン回路 + LEVEL === */}
        <line x1={20} y1={450} x2={46} y2={450} />
        <circle cx={40} cy={450} r={2} className="schem-dot" />
        <ResistorH x={58} y={450} />
        <text x={58} y={470} textAnchor="middle" className="schem-val">R20 5k6</text>
        {/* 並列 C13 5n6 */}
        <line x1={40} y1={450} x2={40} y2={424} />
        <line x1={40} y1={424} x2={55} y2={424} />
        <CapH x={58} y={424} />
        <text x={58} y={413} textAnchor="middle" className="schem-tiny">C13 5n6</text>
        <line x1={61} y1={424} x2={76} y2={424} />
        <line x1={76} y1={424} x2={76} y2={450} />
        <circle cx={76} cy={450} r={2} className="schem-dot" />

        {/* ノード A -> C24 5n6 -> GND */}
        <line x1={70} y1={450} x2={145} y2={450} />
        <circle cx={96} cy={450} r={2} className="schem-dot" />
        <line x1={96} y1={450} x2={96} y2={492} />
        <CapV x={96} y={495} />
        <text x={87} y={499} textAnchor="end" className="schem-tiny">C24 5n6</text>
        <line x1={96} y1={498} x2={96} y2={530} />
        <Gnd x={96} y={530} />

        {/* C15 から TONE B250K -> C16 18n -> GND */}
        <line x1={151} y1={450} x2={200} y2={450} />
        <PotH x={212} y={450} />
        <text x={212} y={422} textAnchor="middle" className="schem-val">TONE</text>
        <text x={212} y={435} textAnchor="middle" className="schem-tiny">B250K</text>
        <line x1={224} y1={450} x2={236} y2={450} />
        <circle cx={236} cy={450} r={2} className="schem-dot" />
        <line x1={236} y1={450} x2={236} y2={492} />
        <CapV x={236} y={495} />
        <text x={245} y={499} className="schem-tiny">C16 18n</text>
        <line x1={236} y1={498} x2={236} y2={530} />
        <Gnd x={236} y={530} />

        {/* LEVEL A100K */}
        <line x1={236} y1={450} x2={262} y2={450} />
        <PotH x={274} y={450} />
        <text x={274} y={409} textAnchor="middle" className="schem-val">LEVEL</text>
        <text x={274} y={422} textAnchor="middle" className="schem-tiny">A100K</text>
        <line x1={286} y1={450} x2={296} y2={450} />
        <line x1={296} y1={450} x2={296} y2={530} />
        <Gnd x={296} y={530} />

        {/* ワイパから C17 47n -> X1 */}
        <line x1={274} y1={439} x2={274} y2={434} />
        <line x1={274} y1={434} x2={302} y2={434} />
        <line x1={302} y1={434} x2={302} y2={450} />
        <line x1={302} y1={450} x2={319} y2={450} />
        <CapH x={322} y={450} />
        <text x={322} y={470} textAnchor="middle" className="schem-val">C17 47n</text>
        <line x1={325} y1={450} x2={370} y2={450} />

        {/* === 下段: ピークフィルタ (X1 + Q3) -> OUT === */}
        <polygon points="370,430 370,470 412,450" fill="none" strokeWidth={1.8} />
        <text x={384} y={454} textAnchor="middle" className="schem-val">X1</text>
        <text x={409} y={492} textAnchor="middle" className="schem-tiny">ジャイレータ Q3</text>
        <text x={409} y={507} textAnchor="middle" className="schem-tiny">共振 119Hz</text>
        <text x={409} y={522} textAnchor="middle" className="schem-tiny">C21/C22 56n</text>
        <line x1={412} y1={450} x2={462} y2={450} />
        <circle cx={466} cy={450} r={4} className="schem-term" />
        <text x={466} y={434} textAnchor="middle" className="schem-term-label">OUT</text>
      </g>

      {/* ------------------------------------------------------------ 交換できるパーツ（タップ可能） */}

      {/* J2 / J3（ゲイン段 1 差動対 -> id="jfet"） */}
      <g
        className={partClass("jfet")}
        role="button"
        tabIndex={0}
        aria-label={`J2〜J5 差動対 JFET（現在: ${jfetBadge}）`}
        aria-pressed={selectedPartId === "jfet"}
        onClick={() => onSelectPart("jfet")}
        onKeyDown={(e) => handlePartKeyDown(e, "jfet", onSelectPart)}
      >
        <rect x={206} y={56} width={88} height={70} rx={8} className="schem-hit" />
        <JfetSym x={226} y={90} />
        <JfetSym x={274} y={90} mirror />
        <line x1={236} y1={103} x2={264} y2={103} className="schem-part-wire" />
        <circle cx={250} cy={103} r={2} className="schem-part-dot" />
        <line x1={250} y1={103} x2={250} y2={126} className="schem-part-wire" />
        <text x={250} y={71} textAnchor="middle" className="schem-part-ref">J2 / J3</text>
        <text x={250} y={120} textAnchor="middle" className="schem-part-badge">{jfetBadge}</text>
      </g>

      {/* D1〜D4（クリッパー -> id="diode"） */}
      <g
        className={partClass("diode")}
        role="button"
        tabIndex={0}
        aria-label={`D1〜D4 クリップ用ダイオード（現在: ${diodeBadge}）`}
        aria-pressed={selectedPartId === "diode"}
        onClick={() => onSelectPart("diode")}
        onKeyDown={(e) => handlePartKeyDown(e, "diode", onSelectPart)}
      >
        <rect x={124} y={268} width={108} height={90} rx={8} className="schem-hit" />
        {/* Tノードからの引込線 */}
        <line x1={178} y1={260} x2={178} y2={277} className="schem-part-wire" />
        <line x1={142} y1={277} x2={214} y2={277} className="schem-part-wire" />
        {/* 左枝 D1, D2（下向き 2本直列） */}
        <line x1={142} y1={277} x2={142} y2={323} className="schem-part-wire" />
        <DiodeV x={142} y={291} />
        <DiodeV x={142} y={310} />
        {/* 右枝 D3, D4（上向き 2本直列） */}
        <line x1={214} y1={277} x2={214} y2={323} className="schem-part-wire" />
        <DiodeV x={214} y={291} up />
        <DiodeV x={214} y={310} up />
        {/* GND へ */}
        <line x1={142} y1={323} x2={214} y2={323} className="schem-part-wire" />
        <line x1={178} y1={323} x2={178} y2={330} className="schem-part-wire" />
        <Gnd x={178} y={330} />
        {/* ラベルを左右ダイオードの中央空間に配置 */}
        <text x={178} y={304} textAnchor="middle" className="schem-part-ref">D1〜D4</text>
        <text x={178} y={352} textAnchor="middle" className="schem-part-badge">{diodeBadge}</text>
      </g>

      {/* J4 / J5（ゲイン段 2 差動対 -> id="jfet"） */}
      <g
        className={partClass("jfet")}
        role="button"
        tabIndex={0}
        aria-label={`J2〜J5 差動対 JFET（現在: ${jfetBadge}）`}
        aria-pressed={selectedPartId === "jfet"}
        onClick={() => onSelectPart("jfet")}
        onKeyDown={(e) => handlePartKeyDown(e, "jfet", onSelectPart)}
      >
        <rect x={274} y={234} width={84} height={70} rx={8} className="schem-hit" />
        <JfetSym x={294} y={268} />
        <JfetSym x={338} y={268} mirror />
        <line x1={304} y1={281} x2={328} y2={281} className="schem-part-wire" />
        <circle cx={316} cy={281} r={2} className="schem-part-dot" />
        <line x1={316} y1={281} x2={316} y2={304} className="schem-part-wire" />
        <text x={316} y={248} textAnchor="middle" className="schem-part-ref">J4 / J5</text>
        <text x={316} y={298} textAnchor="middle" className="schem-part-badge">{jfetBadge}</text>
      </g>

      {/* C15（トーン回路 -> id="c15"） */}
      <g
        className={partClass("c15")}
        role="button"
        tabIndex={0}
        aria-label={`C15 トーン回路コンデンサ（現在: ${c15Badge}）`}
        aria-pressed={selectedPartId === "c15"}
        onClick={() => onSelectPart("c15")}
        onKeyDown={(e) => handlePartKeyDown(e, "c15", onSelectPart)}
      >
        <rect x={113} y={412} width={70} height={76} rx={8} className="schem-hit" />
        <CapH x={148} y={450} />
        <text x={148} y={430} textAnchor="middle" className="schem-part-ref">C15</text>
        <text x={148} y={477} textAnchor="middle" className="schem-part-badge">{c15Badge}</text>
      </g>
    </svg>
  );
}

export const BD2_SCHEMATIC: ProductSchematic = {
  parts: BD2_PARTS,
  Diagram: Bd2Schematic,
};
